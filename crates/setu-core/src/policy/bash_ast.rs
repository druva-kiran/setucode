//! tree-sitter-bash Compound Command & Redirection Analyzer (P3-T2).
use std::path::PathBuf;
use tree_sitter::{Node, Parser};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSegment {
    pub argv: Vec<String>,
    pub redirects: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AstAnalysis {
    pub splittable: bool,
    pub segments: Vec<CommandSegment>,
    pub all_redirect_targets: Vec<PathBuf>,
    pub read_hint: Option<PathBuf>,
}

pub struct BashAstAnalyzer {
    parser: Parser,
}

impl BashAstAnalyzer {
    pub fn new() -> Result<Self, &'static str> {
        let mut parser = Parser::new();
        let lang = tree_sitter_bash::LANGUAGE;
        parser
            .set_language(&lang.into())
            .map_err(|_| "Failed to set tree-sitter-bash language")?;
        Ok(Self { parser })
    }

    /// Analyze a shell command string using tree-sitter-bash AST.
    pub fn analyze(&mut self, command: &str) -> AstAnalysis {
        let tree = match self.parser.parse(command, None) {
            Some(t) => t,
            None => {
                return AstAnalysis {
                    splittable: false,
                    segments: vec![],
                    all_redirect_targets: vec![],
                    read_hint: None,
                };
            }
        };

        let root = tree.root_node();
        if root.has_error() {
            return AstAnalysis {
                splittable: false,
                segments: vec![],
                all_redirect_targets: vec![],
                read_hint: None,
            };
        }

        // Check for non-splittable or dangerous constructs
        let mut splittable = true;
        let mut redirects = Vec::new();
        let mut segments = Vec::new();

        self.inspect_node(root, command.as_bytes(), &mut splittable, &mut redirects);

        if !splittable {
            return AstAnalysis {
                splittable: false,
                segments: vec![],
                all_redirect_targets: redirects,
                read_hint: None,
            };
        }

        // If splittable, extract basic command segments
        self.extract_segments(root, command.as_bytes(), &mut segments);

        // Check for read hint: single clean read-only command like `cat <file>`
        let mut read_hint = None;
        if segments.len() == 1 {
            let seg = &segments[0];
            if !seg.argv.is_empty() {
                let cmd0 = seg.argv[0].as_str();
                if (cmd0 == "cat" || cmd0 == "head" || cmd0 == "tail") && seg.argv.len() >= 2 {
                    let target = &seg.argv[1];
                    if !target.starts_with('-') && seg.redirects.is_empty() {
                        read_hint = Some(PathBuf::from(target));
                    }
                }
            }
        }

        AstAnalysis {
            splittable: true,
            segments,
            all_redirect_targets: redirects,
            read_hint,
        }
    }

    fn inspect_node(
        &self,
        node: Node,
        src: &[u8],
        splittable: &mut bool,
        redirects: &mut Vec<PathBuf>,
    ) {
        let kind = node.kind();

        // Constructs that disable splitting (P3-T2 spec):
        // command_substitution, process_substitution, expansion, variable_assignment, subshell, loops, eval, etc.
        if kind == "command_substitution"
            || kind == "process_substitution"
            || kind == "expansion"
            || kind == "simple_expansion"
            || kind == "variable_assignment"
            || kind == "subshell"
            || kind == "if_statement"
            || kind == "for_statement"
            || kind == "while_statement"
            || kind == "case_statement"
        {
            *splittable = false;
        }

        // Check for redirect nodes: file_redirect
        if kind == "file_redirect"
            && let Some(dest) = node.child_by_field_name("destination")
            && let Ok(text) = dest.utf8_text(src)
            && text != "/dev/null"
            && !text.starts_with('&')
        {
            redirects.push(PathBuf::from(text.trim()));
        }

        // Inspect children recursively
        let count = node.child_count();
        for i in 0..count {
            if let Some(child) = node.child(i) {
                self.inspect_node(child, src, splittable, redirects);
            }
        }
    }

    fn extract_segments(&self, node: Node, src: &[u8], segments: &mut Vec<CommandSegment>) {
        if node.kind() == "command" {
            let mut argv = Vec::new();
            let mut seg_redirects = Vec::new();

            let count = node.child_count();
            for i in 0..count {
                if let Some(child) = node.child(i) {
                    if child.kind() == "file_redirect" {
                        if let Some(dest) = child.child_by_field_name("destination")
                            && let Ok(text) = dest.utf8_text(src)
                            && text != "/dev/null"
                        {
                            seg_redirects.push(PathBuf::from(text.trim()));
                        }
                    } else if (child.kind() == "word"
                        || child.kind() == "string"
                        || child.kind() == "command_name")
                        && let Ok(text) = child.utf8_text(src)
                    {
                        argv.push(text.trim_matches('"').trim_matches('\'').to_string());
                    }
                }
            }

            if !argv.is_empty() {
                // Check if tee was used
                if argv[0] == "tee" && argv.len() >= 2 {
                    for arg in &argv[1..] {
                        if !arg.starts_with('-') {
                            seg_redirects.push(PathBuf::from(arg));
                        }
                    }
                }

                segments.push(CommandSegment {
                    argv,
                    redirects: seg_redirects,
                });
            }
            return;
        }

        let count = node.child_count();
        for i in 0..count {
            if let Some(child) = node.child(i) {
                self.extract_segments(child, src, segments);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plain_command_splitting() {
        let mut analyzer = BashAstAnalyzer::new().unwrap();
        let res = analyzer.analyze("cargo check && git status");
        assert!(res.splittable);
        assert_eq!(res.segments.len(), 2);
        assert_eq!(res.segments[0].argv, vec!["cargo", "check"]);
        assert_eq!(res.segments[1].argv, vec!["git", "status"]);
    }

    #[test]
    fn test_dangerous_substitution_blocks_splitting() {
        let mut analyzer = BashAstAnalyzer::new().unwrap();
        let res = analyzer.analyze("echo $(whoami) && ls");
        assert!(!res.splittable);
    }

    #[test]
    fn test_variable_expansion_blocks_splitting() {
        let mut analyzer = BashAstAnalyzer::new().unwrap();
        let res = analyzer.analyze("rm -rf $TARGET_DIR");
        assert!(!res.splittable);
    }

    #[test]
    fn test_file_redirection_extraction() {
        let mut analyzer = BashAstAnalyzer::new().unwrap();
        let res = analyzer.analyze("echo 'hello' > output.txt");
        assert!(res.splittable);
        assert_eq!(res.all_redirect_targets, vec![PathBuf::from("output.txt")]);
    }

    #[test]
    fn test_read_hint_extraction() {
        let mut analyzer = BashAstAnalyzer::new().unwrap();
        let res = analyzer.analyze("cat src/lib.rs");
        assert_eq!(res.read_hint, Some(PathBuf::from("src/lib.rs")));
    }
}

//! Host-side domain and Git credential proxies.
use crate::SandboxError;

pub struct NetworkProxy {
    #[allow(dead_code)]
    port: u16,
    #[allow(dead_code)]
    allowed_domains: Vec<String>,
}

impl NetworkProxy {
    pub fn new(port: u16, allowed_domains: Vec<String>) -> Self {
        Self {
            port,
            allowed_domains,
        }
    }

    pub async fn start(&self) -> Result<(), SandboxError> {
        Ok(())
    }
}

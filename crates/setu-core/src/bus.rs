//! Typed EventBus with broadcast channel and leak-free RAII subscription guards.
use setu_protocol::Event;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{broadcast, mpsc};

pub struct EventBus {
    broadcast_tx: broadcast::Sender<Event>,
    durable_tx: mpsc::UnboundedSender<Event>,
    active_subscribers: Arc<AtomicUsize>,
}

impl EventBus {
    pub fn new() -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (broadcast_tx, _) = broadcast::channel(1024);
        let (durable_tx, durable_rx) = mpsc::unbounded_channel();
        (
            Self {
                broadcast_tx,
                durable_tx,
                active_subscribers: Arc::new(AtomicUsize::new(0)),
            },
            durable_rx,
        )
    }

    /// Publish an event to both the UI broadcast channel and the durable disk persistence sink.
    pub fn publish(&self, event: Event) {
        // Broadcast can lag if UI is slow, but disk persistence via unbounded mpsc will never drop
        let _ = self.broadcast_tx.send(event.clone());
        let _ = self.durable_tx.send(event);
    }

    /// Subscribe to the broadcast channel with an RAII guard.
    pub fn subscribe(&self) -> (broadcast::Receiver<Event>, SubscriptionGuard) {
        self.active_subscribers.fetch_add(1, Ordering::SeqCst);
        let rx = self.broadcast_tx.subscribe();
        let guard = SubscriptionGuard {
            active_counter: self.active_subscribers.clone(),
        };
        (rx, guard)
    }

    pub fn active_subscriber_count(&self) -> usize {
        self.active_subscribers.load(Ordering::SeqCst)
    }
}

impl Default for EventBus {
    fn default() -> Self {
        let (bus, _) = Self::new();
        bus
    }
}

/// RAII Subscription Guard that automatically decrements active subscriber count on Drop.
pub struct SubscriptionGuard {
    active_counter: Arc<AtomicUsize>,
}

impl Drop for SubscriptionGuard {
    fn drop(&mut self) {
        self.active_counter.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use setu_protocol::TurnId;
    use uuid::Uuid;

    #[tokio::test]
    async fn test_subscription_guard_raii_hygiene() {
        let (bus, mut durable_rx) = EventBus::new();
        assert_eq!(bus.active_subscriber_count(), 0);

        {
            let (mut rx1, _guard1) = bus.subscribe();
            let (_rx2, _guard2) = bus.subscribe();
            assert_eq!(bus.active_subscriber_count(), 2);

            let event = Event::TurnStarted {
                turn: TurnId(Uuid::from_u128(1)),
            };
            bus.publish(event.clone());

            let received = rx1.recv().await.unwrap();
            assert_eq!(received, event);

            let persisted = durable_rx.recv().await.unwrap();
            assert_eq!(persisted, event);
        }

        // Once guards are dropped, active subscribers count MUST return to baseline 0
        assert_eq!(bus.active_subscriber_count(), 0);
    }
}

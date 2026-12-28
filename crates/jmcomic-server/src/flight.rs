//! 通用单飞组件：合并同一键上正在进行的异步加载，完成后不保留结果。

use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
};

use tokio::sync::watch;

type SharedResult<T> = Result<Arc<T>, String>;
type FlightReceiver<T> = watch::Receiver<Option<SharedResult<T>>>;
type FlightSender<T> = watch::Sender<Option<SharedResult<T>>>;

/// 同键异步加载单飞表。
///
/// 只保存正在进行的加载；领队完成后通知所有等待者并立即移除条目，下一次请求会重新加载。
/// 领队失败或中途取消也会通知等待者并清理条目，避免键永久卡在进行中状态。
pub struct SingleFlight<T> {
    flights: Mutex<HashMap<String, FlightReceiver<T>>>,
    cancel_message: &'static str,
}

impl<T> SingleFlight<T> {
    /// 使用指定的取消提示文案创建空的单飞表。
    pub fn new(cancel_message: &'static str) -> Self {
        Self {
            flights: Mutex::new(HashMap::new()),
            cancel_message,
        }
    }

    /// 移除指定单飞条目。
    fn remove_flight(&self, key: &str) {
        self.flights
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(key);
    }
}

impl<T: Send + Sync> SingleFlight<T> {
    /// 同一键只有一个领队执行加载，其余并发请求等待并复用本次结果。
    pub async fn get_or_load<F, Fut>(&self, key: &str, loader: F) -> eyre::Result<Arc<T>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = eyre::Result<T>> + Send,
    {
        enum Role<T> {
            Leader(FlightSender<T>),
            Follower(FlightReceiver<T>),
        }
        let role = {
            let mut flights = self
                .flights
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(receiver) = flights.get(key) {
                Role::Follower(receiver.clone())
            } else {
                let (sender, receiver) = watch::channel(None);
                flights.insert(key.to_string(), receiver);
                Role::Leader(sender)
            }
        };
        match role {
            Role::Leader(sender) => self.lead_flight(key, sender, loader).await,
            Role::Follower(mut receiver) => loop {
                if let Some(result) = receiver.borrow().clone() {
                    return result.map_err(|message| eyre::eyre!(message));
                }
                if receiver.changed().await.is_err() {
                    return Err(eyre::eyre!(self.cancel_message));
                }
            },
        }
    }

    /// 执行领队加载，完成或取消时通知等待者并清理单飞条目。
    async fn lead_flight<F, Fut>(
        &self,
        key: &str,
        sender: FlightSender<T>,
        loader: F,
    ) -> eyre::Result<Arc<T>>
    where
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = eyre::Result<T>> + Send,
    {
        struct FlightGuard<'a, T> {
            flights: &'a SingleFlight<T>,
            key: String,
            sender: FlightSender<T>,
            cancel_message: &'static str,
            completed: bool,
        }
        impl<T> Drop for FlightGuard<'_, T> {
            fn drop(&mut self) {
                if !self.completed {
                    let _ = self.sender.send(Some(Err(self.cancel_message.to_string())));
                    self.flights.remove_flight(&self.key);
                }
            }
        }
        let mut guard = FlightGuard {
            flights: self,
            key: key.to_string(),
            sender,
            cancel_message: self.cancel_message,
            completed: false,
        };
        let outcome: SharedResult<T> = match loader().await {
            Ok(value) => Ok(Arc::new(value)),
            Err(err) => Err(err.to_string()),
        };
        guard.completed = true;
        let _ = guard.sender.send(Some(outcome.clone()));
        self.remove_flight(key);
        outcome.map_err(|message| eyre::eyre!(message))
    }
}

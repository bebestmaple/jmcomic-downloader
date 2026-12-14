use serde::{Deserialize, Serialize};
use specta::Type;

/// 网络代理模式：直连、系统代理或手动代理。
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, Type)]
pub enum ProxyMode {
    #[default]
    System,
    NoProxy,
    Custom,
}

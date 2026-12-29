pub mod gomoku;
pub mod manager;
pub mod xiangqi;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

/// Extensible mini-game plugin metadata (faithful Rust port of Homealo `MiniGameDescriptor`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MiniGameDescriptor {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub subtitle: String,
    pub description: String,
    pub supports_single_player: bool,
    pub supports_local_two_player: bool,
    pub supports_authoritative_multiplayer: bool,
}

/// Rust trait equivalent of Homealo's `IMiniGameModule`.
/// All game rules and AI engines live strictly inside `core-games` and plug into `MiniGameRegistry`.
pub trait MiniGameModule: Send + Sync {
    fn descriptor(&self) -> MiniGameDescriptor;
}

/// Thread-safe registry of built-in and extensible mini-game modules.
pub struct MiniGameRegistry {
    modules: Vec<Arc<dyn MiniGameModule>>,
}

impl Default for MiniGameRegistry {
    fn default() -> Self {
        Self::new_default()
    }
}

impl MiniGameRegistry {
    pub fn new_default() -> Self {
        let mut reg = Self {
            modules: Vec::with_capacity(2),
        };
        reg.register(Arc::new(xiangqi::XiangqiGameModule));
        reg.register(Arc::new(gomoku::GomokuGameModule));
        reg
    }

    pub fn register(&mut self, module: Arc<dyn MiniGameModule>) {
        let id = module.descriptor().id;
        if !self
            .modules
            .iter()
            .any(|m| m.descriptor().id.eq_ignore_ascii_case(&id))
        {
            self.modules.push(module);
        }
    }

    pub fn list_descriptors(&self) -> Vec<MiniGameDescriptor> {
        self.modules.iter().map(|m| m.descriptor()).collect()
    }

    pub fn find(&self, id: &str) -> Option<Arc<dyn MiniGameModule>> {
        self.modules
            .iter()
            .find(|m| m.descriptor().id.eq_ignore_ascii_case(id))
            .cloned()
    }
}

/// Atomic cancellation token shared across background AI/assistant/review worker threads.
#[derive(Clone, Debug, Default)]
pub struct CancelToken {
    flag: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
        }
    }

    #[inline]
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }

    #[inline]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GameKind {
    Xiangqi,
    Gomoku,
}

impl GameKind {
    pub fn as_id(self) -> &'static str {
        match self {
            Self::Xiangqi => "xiangqi",
            Self::Gomoku => "gomoku",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim().to_ascii_lowercase().as_str() {
            "xiangqi" | "chess" => Some(Self::Xiangqi),
            "gomoku" | "gobang" | "renju" => Some(Self::Gomoku),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayMode {
    SinglePlayer,
    LocalTwoPlayer,
    OnlineChannel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SeatRole {
    Spectator,
    /// Red in Xiangqi, Black in Gomoku (first mover).
    First,
    /// Black in Xiangqi, White in Gomoku (second mover).
    Second,
}

impl SeatRole {
    pub fn side_sign(self) -> i32 {
        match self {
            Self::First => 1,
            Self::Second => -1,
            Self::Spectator => 0,
        }
    }
}

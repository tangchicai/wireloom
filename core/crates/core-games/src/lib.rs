pub mod gomoku;
pub mod manager;
pub mod xiangqi;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

/// Static metadata for a built-in mini-game module (zero heap allocation, static dispatch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MiniGameDescriptor {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    pub subtitle: &'static str,
    pub description: &'static str,
    pub supports_single_player: bool,
    pub supports_local_two_player: bool,
    pub supports_authoritative_multiplayer: bool,
}

/// Static registry of built-in mini-game modules (replaces C#-style `Arc<dyn IMiniGameModule>`).
#[derive(Clone, Copy, Debug, Default)]
pub struct MiniGameRegistry;

impl MiniGameRegistry {
    pub const ALL: [GameKind; 2] = [GameKind::Xiangqi, GameKind::Gomoku];

    pub const fn new_default() -> Self {
        Self
    }

    pub fn list_descriptors(&self) -> Vec<MiniGameDescriptor> {
        Self::ALL.iter().map(|&k| *k.descriptor()).collect()
    }

    pub fn find(&self, id: &str) -> Option<&'static MiniGameDescriptor> {
        GameKind::from_id(id).map(GameKind::descriptor)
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
    pub const fn as_id(self) -> &'static str {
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

    pub const fn descriptor(self) -> &'static MiniGameDescriptor {
        match self {
            Self::Xiangqi => &xiangqi::XIANGQI_DESCRIPTOR,
            Self::Gomoku => &gomoku::GOMOKU_DESCRIPTOR,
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
    #[inline]
    pub const fn side_sign(self) -> i32 {
        match self {
            Self::First => 1,
            Self::Second => -1,
            Self::Spectator => 0,
        }
    }
}

/// Serde adapter for fixed-size `[i8; N]` boards (preserves JSON array compatibility with saves).
pub(crate) mod serde_fixed_board {
    use serde::de::{SeqAccess, Visitor};
    use serde::ser::SerializeSeq;
    use serde::{Deserializer, Serializer};
    use std::fmt;

    pub fn serialize<const N: usize, S: Serializer>(
        board: &[i8; N],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(N))?;
        for &v in board {
            seq.serialize_element(&v)?;
        }
        seq.end()
    }

    pub fn deserialize<'de, const N: usize, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[i8; N], D::Error> {
        struct BoardVisitor<const N: usize>;
        impl<'de, const N: usize> Visitor<'de> for BoardVisitor<N> {
            type Value = [i8; N];
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a sequence of up to {N} board i8 cells")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<[i8; N], A::Error> {
                let mut out = [0i8; N];
                let mut i = 0;
                while let Some(v) = seq.next_element::<i8>()? {
                    if i < N {
                        out[i] = v;
                    }
                    i += 1;
                }
                Ok(out)
            }
        }
        deserializer.deserialize_seq(BoardVisitor::<N>)
    }
}

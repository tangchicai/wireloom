pub mod engine;
pub mod rules;

use crate::{MiniGameDescriptor, MiniGameModule};

pub struct GomokuGameModule;

impl MiniGameModule for GomokuGameModule {
    fn descriptor(&self) -> MiniGameDescriptor {
        MiniGameDescriptor {
            id: "gomoku".into(),
            name: "Gomoku 15×15".into(),
            icon: "●".into(),
            subtitle: "Freestyle · Pro Renju Forbidden".into(),
            description: "Standard 15×15 Gomoku with Freestyle & strict recursive Renju forbidden-move rules (Overline, Double-Three, Double-Four), 10-tier Alpha-Beta AI, assistant, review, and channel multiplayer.".into(),
            supports_single_player: true,
            supports_local_two_player: true,
            supports_authoritative_multiplayer: true,
        }
    }
}

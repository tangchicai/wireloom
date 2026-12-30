pub mod engine;
pub mod rules;

use crate::MiniGameDescriptor;

pub const GOMOKU_DESCRIPTOR: MiniGameDescriptor = MiniGameDescriptor {
    id: "gomoku",
    name: "Gomoku 15×15",
    icon: "●",
    subtitle: "Freestyle · Pro Renju Forbidden",
    description: "Standard 15×15 Gomoku with Freestyle & strict recursive Renju forbidden-move rules (Overline, Double-Three, Double-Four), 10-tier Alpha-Beta AI, assistant, review, and channel multiplayer.",
    supports_single_player: true,
    supports_local_two_player: true,
    supports_authoritative_multiplayer: true,
};

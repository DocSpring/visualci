use loco_rs::prelude::*;

pub use super::_entities::reviews::{self, ActiveModel, Entity, Model};

impl ActiveModelBehavior for ActiveModel {}

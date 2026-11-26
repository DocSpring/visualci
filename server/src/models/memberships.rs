use loco_rs::prelude::*;

pub use super::_entities::memberships::{self, ActiveModel, Entity, Model};

impl ActiveModelBehavior for ActiveModel {}

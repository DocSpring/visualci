use loco_rs::prelude::*;

pub use super::_entities::credit_transactions::{self, ActiveModel, Entity, Model};

impl ActiveModelBehavior for ActiveModel {}

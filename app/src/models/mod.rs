//! Models. The auth side's (users, tokens) are `visualci subdomains`'; the domain's are `visualci features'` (sc-8900).

mod tokens;
mod user;

pub use tokens::{ProjectToken, UserToken, token_hash};
pub use user::{User, Users};

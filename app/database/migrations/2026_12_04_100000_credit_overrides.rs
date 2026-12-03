//! Per-organization credit overrides (sc-8900): staff raise an organization's monthly credits for a while, such as a
//! big open source project that needs more than the standard pool (`domain::credit_overrides`).
//!
//! `credit_overrides` holds at most one override per organization. It applies through `until` (a UTC date, inclusive)
//! and is read at the time it's needed, so once that day is over the organization is back on its plan's allowance
//! with nothing to run. `label` is what the organization's billing page shows ("Open source sponsorship"); `reason` is
//! staff's own note and isn't shown to customers. Clearing one deletes the row.
//!
//! `credit_override_audit` is every change, for staff: who made it (a user, or `console`), the monthly allowance
//! before and after, the override set (none when it was cleared) and the reason.

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r#"
CREATE TABLE credit_overrides (
    organization_id BIGINT PRIMARY KEY REFERENCES organizations(id) ON DELETE CASCADE,
    -- The monthly allowance while it applies, in place of the plan's.
    credits BIGINT NOT NULL CHECK (credits > 0),
    -- The last day it applies (UTC).
    until DATE NOT NULL,
    label TEXT NOT NULL,
    reason TEXT NOT NULL,
    set_by BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX credit_overrides_until ON credit_overrides (until);

CREATE TABLE credit_override_audit (
    id BIGSERIAL PRIMARY KEY,
    organization_id BIGINT NOT NULL REFERENCES organizations(id) ON DELETE CASCADE,
    user_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    -- Who: a staff member's email, or `console`.
    actor TEXT NOT NULL,
    old_allowance BIGINT NOT NULL,
    new_allowance BIGINT NOT NULL,
    -- The override set; all NULL when it was cleared.
    credits BIGINT,
    until DATE,
    label TEXT,
    reason TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX credit_override_audit_organization ON credit_override_audit (organization_id, created_at);
"#;

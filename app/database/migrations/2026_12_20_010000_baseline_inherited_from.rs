//! Which base-branch build's approval settled a pull request build (`inherited::settle_on_approval`): its `inherited`
//! baselines name that build, so rejecting it withdraws exactly them, whichever review they came from (one it carried
//! from an earlier build included).

use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.query(SCHEMA).unprepared().await?;
    Ok(())
}

const SCHEMA: &str = r"
SET LOCAL lock_timeout = '5s';
ALTER TABLE baselines ADD COLUMN inherited_from_build_id bigint;
COMMENT ON COLUMN baselines.inherited_from_build_id IS 'For an inherited approval: the base-branch build whose approval settled this pull request build.';
";

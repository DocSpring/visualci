//! The Staff plan: DocSpring's own organizations, unlimited and never offered (set with `org:set-plan`).
use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261201_000002_staff_plan"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "ALTER TABLE organizations DROP CONSTRAINT IF EXISTS organizations_plan_check; \
                 ALTER TABLE organizations ADD CONSTRAINT organizations_plan_check \
                   CHECK (plan IN ('free', 'team', 'staff'));",
            )
            .await?;
        Ok(())
    }

    async fn down(&self, m: &SchemaManager) -> Result<(), DbErr> {
        m.get_connection()
            .execute_unprepared(
                "UPDATE organizations SET plan = 'free' WHERE plan = 'staff'; \
                 ALTER TABLE organizations DROP CONSTRAINT IF EXISTS organizations_plan_check; \
                 ALTER TABLE organizations ADD CONSTRAINT organizations_plan_check CHECK (plan IN ('free', 'team'));",
            )
            .await?;
        Ok(())
    }
}

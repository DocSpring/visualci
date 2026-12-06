//! Credit overrides: staff raise an organization's monthly credits until a date or with no end date, with an audit row; the usage answer
//! and the allowance follow it; once it ends the organization is back on its plan's allowance; its admins are
//! emailed once a week before it ends; and `org:set-credits` refuses what it should.

use app::domain::credit_overrides::{self, Actor, Change};
use app::domain::credits;
use app::models::User;
use app::testing::fixtures;
use laravel::db;
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::{ToSpan, civil::Date};

/// An audit row: actor, old and new allowance, credits, reason, user.
type AuditRow = (String, i64, i64, Option<i64>, String, Option<i64>);

fn days(n: i64) -> Date {
    credit_overrides::today().checked_add(n.days()).expect("a date")
}

fn change<'a>(org: &'a str, credits: i64, until: Date, reason: &'a str) -> Change<'a> {
    Change { org, credits, until: Some(until), label: Some("Open source sponsorship"), reason }
}

async fn staff() -> laravel::Result<User> {
    create!(User { pid: laravel::str::uuid7(), name: "Nathan", email: "staff@example.com", staff: true }).await
}

#[laravel::test]
async fn staff_raise_the_allowance_with_an_audit_row(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let staff = staff().await?;
    let until = days(30);
    let answer =
        credit_overrides::set(change("acme", 3_000_000, until, "big open source project"), Actor::Staff(&staff))
            .await?
            .expect("set");
    assert_eq!(answer["allowance"], 3_000_000, "{answer}");
    assert_eq!(answer["was"]["allowance"], 25_000, "{answer}");
    assert_eq!(answer["override"]["until"], until.to_string(), "{answer}");

    let usage = credits::usage(&org).await?;
    assert_eq!(usage["included_credits"], 3_000_000);
    assert_eq!(usage["credit_override"]["label"], "Open source sponsorship");
    assert_eq!(usage["credit_override"]["credits"], 3_000_000);
    assert!(usage["credit_override"].get("reason").is_none(), "staff's reason isn't shown to customers: {usage}");

    // Builds can use the raised allowance: 100,000 credits on Free would otherwise be out of credits.
    credits::spend(org.id, 100_000, "build", None, None, None).await?;
    assert!(!credits::out_of_credits(&org).await?);
    assert_eq!(credits::credits_left(&org).await?, 2_900_000);

    // The same again records it again; clearing it records the way back.
    credit_overrides::set(change("acme", 3_000_000, until, "big open source project"), Actor::Console).await?.unwrap();
    credit_overrides::clear("acme", "the project moved to Team", Actor::Console).await?.expect("cleared");
    let id = org.id;
    let rows = db::query!(
        "SELECT actor, old_allowance, new_allowance, credits, reason, user_id FROM credit_override_audit \
         WHERE organization_id = {id} ORDER BY id"
    )
    .select()
    .await?;
    let audit: Vec<AuditRow> = rows
        .iter()
        .map(|r| {
            Ok((
                r.try_get("actor")?,
                r.try_get("old_allowance")?,
                r.try_get("new_allowance")?,
                r.try_get("credits")?,
                r.try_get("reason")?,
                r.try_get("user_id")?,
            ))
        })
        .collect::<laravel::Result<_>>()?;
    assert_eq!(
        audit,
        [
            (
                "staff@example.com".into(),
                25_000,
                3_000_000,
                Some(3_000_000),
                "big open source project".into(),
                Some(staff.id)
            ),
            ("console".into(), 3_000_000, 3_000_000, Some(3_000_000), "big open source project".into(), None),
            ("console".into(), 3_000_000, 25_000, None, "the project moved to Team".into(), None),
        ]
    );
    assert!(credits::usage(&org).await?.get("credit_override").is_none());
    assert!(credits::out_of_credits(&org).await?, "back on Free's 25,000 with 100,000 used");
    Ok(())
}

/// Nathan, 6 Dec 2026: a raise may have no end date. It lasts until staff change it: no reminder, and no end date on
/// the billing page.
#[laravel::test]
async fn a_raise_with_no_end_date_lasts_until_staff_change_it(app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    let admin =
        create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    fixtures::member(&org, &admin, "admin").await?;
    let open = Change {
        org: "acme",
        credits: 3_000_000,
        until: None,
        label: Some("Open source sponsorship"),
        reason: "big open source project, no end date",
    };
    let answer = credit_overrides::set(open, Actor::Console).await?.expect("set");
    assert_eq!(answer["override"]["until"], serde_json::Value::Null, "{answer}");
    let usage = credits::usage(&org).await?;
    assert_eq!(usage["included_credits"], 3_000_000);
    assert_eq!(usage["credit_override"]["until"], serde_json::Value::Null, "{usage}");
    let live = credit_overrides::live(org.id).await?.expect("it applies");
    assert!(live.applies_on(days(3650)), "still in ten years");
    app.command("credits:override-reminders").await.assert_successful().assert_output_contains("queued 0 emails");

    // The console sets one without --until too.
    app.command("org:set-credits --org acme --credits 4000000 --reason \"raised again, still open-ended\"")
        .await
        .assert_successful()
        .assert_output_contains("acme: 4000000 credits a month with no end date");
    app.command("org:set-credits --org acme --reason \"no credits given\"")
        .await
        .assert_failed()
        .assert_error_output_contains("--credits");
    Ok(())
}

#[laravel::test]
async fn an_ended_override_falls_back_to_the_plans_allowance(_app: Application) -> laravel::Result<()> {
    let org = fixtures::organization("acme").await?;
    credit_overrides::set(change("acme", 3_000_000, days(1), "a short trial of more credits"), Actor::Console)
        .await?
        .unwrap();
    credits::spend(org.id, 30_000, "build", None, None, None).await?;
    assert!(!credits::out_of_credits(&org).await?);

    // Its last day was yesterday.
    let (id, yesterday) = (org.id, days(-1));
    db::query!("UPDATE credit_overrides SET until = {yesterday} WHERE organization_id = {id}").update().await?;
    let usage = credits::usage(&org).await?;
    assert_eq!(usage["included_credits"], 25_000);
    assert!(usage.get("credit_override").is_none(), "{usage}");
    assert_eq!(usage["out_of_credits"], true);
    assert!(credits::out_of_credits(&org).await?);
    let blocked = credits::blocked(&org, "https://app.visualci.test", None).await?.expect("blocked");
    assert_eq!(blocked["credits_limit"], 25_000);
    Ok(())
}

#[laravel::test]
async fn refuses_what_staff_should_fix(_app: Application) -> laravel::Result<()> {
    fixtures::organization("acme").await?;
    let refused =
        |c: Change<'static>| async move { credit_overrides::set(c, Actor::Console).await.unwrap().unwrap_err() };
    assert!(refused(change("nope", 3_000_000, days(30), "a good reason")).await.contains("no organization nope"));
    assert!(refused(change("acme", 3_000_000, days(30), "  ")).await.contains("give a reason"));
    assert!(refused(change("acme", 3_000_000, days(0), "a good reason")).await.contains("after today"));
    assert!(refused(change("acme", 20_000, days(30), "a good reason")).await.contains("raises the allowance"));
    assert!(
        credit_overrides::clear("acme", "nothing to clear", Actor::Console)
            .await?
            .unwrap_err()
            .contains("has no credit override")
    );
    Ok(())
}

#[laravel::test]
async fn the_console_command_sets_clears_and_refuses(app: Application) -> laravel::Result<()> {
    fixtures::organization("acme").await?;
    let until = days(30);
    app.command(&format!(
        "org:set-credits --org acme --credits 3000000 --until {until} --label \"Open source sponsorship\" \
         --reason \"big open source project\""
    ))
    .await
    .assert_successful()
    .assert_output_contains("acme: 3000000 credits a month until");
    app.command("org:set-credits --org acme --clear --reason \"back to Free\"")
        .await
        .assert_successful()
        .assert_output_contains("back to the plan's 25000");
    app.command(&format!("org:set-credits --org nope --credits 3000000 --until {until} --reason \"a good reason\""))
        .await
        .assert_failed()
        .assert_error_output_contains("no organization nope");
    let past = days(-3);
    app.command(&format!("org:set-credits --org acme --credits 3000000 --until {past} --reason \"a good reason\""))
        .await
        .assert_failed()
        .assert_error_output_contains("after today");
    app.command(&format!("org:set-credits --org acme --credits 3000000 --until {until} --reason x"))
        .await
        .assert_failed()
        .assert_error_output_contains("give a reason");
    Ok(())
}

#[laravel::test]
async fn admins_are_emailed_once_a_week_before_it_ends(app: Application) -> laravel::Result<()> {
    let ending = fixtures::organization("ending").await?;
    let later = fixtures::organization("later").await?;
    let admin =
        create!(User { pid: laravel::str::uuid7(), name: "Ada", email: "ada@example.com", staff: false }).await?;
    let member =
        create!(User { pid: laravel::str::uuid7(), name: "Bea", email: "bea@example.com", staff: false }).await?;
    fixtures::member(&ending, &admin, "admin").await?;
    fixtures::member(&ending, &member, "member").await?;
    fixtures::member(&later, &admin, "admin").await?;
    credit_overrides::set(change("ending", 3_000_000, days(5), "ends this week"), Actor::Console).await?.unwrap();
    credit_overrides::set(change("later", 3_000_000, days(30), "ends next month"), Actor::Console).await?.unwrap();

    app.command("credits:override-reminders").await.assert_successful().assert_output_contains("queued 1 emails");
    app.command("credits:override-reminders").await.assert_successful().assert_output_contains("queued 0 emails");
    let rows = db::query!("SELECT kind, recipient, organization_id FROM emails ORDER BY id").select().await?;
    let sent: Vec<(String, String, i64)> = rows
        .iter()
        .map(|r| Ok((r.try_get("kind")?, r.try_get("recipient")?, r.try_get("organization_id")?)))
        .collect::<laravel::Result<_>>()?;
    assert_eq!(sent, [("credit_override_ending".to_string(), "ada@example.com".to_string(), ending.id)]);

    // Extended to a date that's again within the week: reminded again, for the new date.
    credit_overrides::set(change("ending", 3_000_000, days(6), "extended by a day"), Actor::Console).await?.unwrap();
    app.command("credits:override-reminders").await.assert_successful().assert_output_contains("queued 1 emails");
    Ok(())
}

#[test]
fn the_reminder_says_what_happens_next() {
    let kind = app::notify::Kind::CreditOverrideEnding {
        label: "Open source sponsorship".into(),
        credits: 3_000_000,
        until: "1 June 2027".into(),
        plan: "Free".into(),
        plan_credits: 25_000,
    };
    let about = app::notify::About { org_name: "Acme", org_slug: "acme", app_url: "https://app.visualci.test" };
    let r = app::notify::render(&kind, &about);
    assert_eq!(r.subject, "Acme's extra VisualCI credits run until 1 June 2027");
    assert!(r.text.contains("3,000,000 credits a month from VisualCI (Open source sponsorship) until 1 June 2027"));
    assert!(r.text.contains("back to the Free plan's 25,000 credits a month"), "{}", r.text);
    assert!(r.text.contains("https://app.visualci.test/acme/billing"));
}

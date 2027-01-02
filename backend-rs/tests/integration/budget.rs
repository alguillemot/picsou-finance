//! Integration tests of the budget module (track T3), over HTTP.

use std::sync::Arc;

use chrono::NaiveDate;
use picsou::budget::ai_job::{
    AiCategorizer, CategorizationInput, CategorizationResult, CategoryOption, CategorySuggestion,
    Example,
};
use picsou::budget::logos::DuckDuckGo;
use picsou::ledger::accounts::{self, NewAccount};
use picsou::ledger::model::{Account, AccountType, NewTransaction};
use picsou::ledger::transactions;
use picsou::testing::{Client, TestApp, epoch};
use rust_decimal::Decimal;
use serde_json::{Value, json};

fn d(v: &str) -> Decimal {
    v.parse().unwrap()
}

fn day(v: &str) -> NaiveDate {
    v.parse().unwrap()
}

struct Ctx {
    app: TestApp,
    member: i64,
    client: Client,
}

async fn ctx() -> Ctx {
    let app = TestApp::with_admin().await;
    let (_, member) = app.create_member("alice", "password-1234").await;
    let client = app.login("alice", "password-1234").await;
    Ctx {
        app,
        member,
        client,
    }
}

impl Ctx {
    async fn account(&self, name: &str, account_type: AccountType) -> Account {
        let mut draft = NewAccount::new(self.member, name, account_type);
        draft.current_balance = d("1000");
        accounts::insert(&self.app.state.db, &draft, epoch())
            .await
            .unwrap()
    }

    async fn tx(
        &self,
        account: &Account,
        date: &str,
        amount: &str,
        label: &str,
        category: Option<i64>,
    ) -> i64 {
        let mut row = NewTransaction::new(account.id, day(date), label, d(amount));
        row.counterparty = Some(label.to_owned());
        row.category_id = category;
        transactions::insert(&self.app.state.db, &row, epoch())
            .await
            .unwrap()
            .id
    }

    async fn category(&self, name: &str, kind: &str, parent: Option<i64>) -> i64 {
        let r = self
            .client
            .post("/api/categories")
            .json(&json!({"name": name, "kind": kind, "parentId": parent}))
            .send()
            .await;
        assert_eq!(r.status, 201, "{}", r.text());
        r.json()["id"].as_i64().unwrap()
    }

    async fn get(&self, path: &str) -> Value {
        let r = self.client.get(path).send().await;
        assert_eq!(r.status, 200, "{path}: {}", r.text());
        r.json()
    }
}

fn num(v: &Value) -> String {
    v.to_string()
}

#[tokio::test]
async fn categories_are_seeded_on_first_read_and_follow_the_one_level_tree() {
    let c = ctx().await;
    let all = c.get("/api/categories").await;
    assert_eq!(all.as_array().unwrap().len(), 20);
    assert_eq!(all[0]["name"], "Courses");

    let leisure = c.category("Sorties", "EXPENSE", None).await;
    assert_eq!(c.get("/api/categories").await[20]["sortOrder"], 20);
    let cinema = c.category("Cinéma", "EXPENSE", Some(leisure)).await;
    let r = c
        .client
        .post("/api/categories")
        .json(&json!({"name": "Prime", "kind": "INCOME", "parentId": leisure}))
        .send()
        .await;
    assert_eq!(
        (r.status.as_u16(), r.json()["detail"].clone()),
        (400, json!("A sub-category must share its parent's kind"))
    );
    let r = c
        .client
        .post("/api/categories")
        .json(&json!({"name": "x", "kind": "EXPENSE", "parentId": cinema}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "Categories support a single level of nesting"
    );
    let r = c
        .client
        .put(&format!("/api/categories/{cinema}"))
        .json(&json!({"name": "x", "kind": "EXPENSE", "parentId": cinema}))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "A category cannot be its own parent");
    let r = c
        .client
        .put(&format!("/api/categories/{leisure}"))
        .json(&json!({"name": "x", "kind": "INCOME"}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "A category with sub-categories cannot change kind"
    );
    let r = c
        .client
        .post("/api/categories")
        .json(&json!({"name": "x", "kind": "EXPENSE", "parentId": 999999}))
        .send()
        .await;
    assert_eq!(
        (r.status.as_u16(), r.json()["detail"].clone()),
        (404, json!("Category not found"))
    );
    let r = c
        .client
        .post("/api/categories")
        .json(&json!({"name": " "}))
        .send()
        .await;
    assert_eq!(r.status, 422);
    assert_eq!(
        r.json()["errors"],
        json!({"name": "must not be blank", "kind": "must not be null"})
    );

    let r = c
        .client
        .delete(&format!("/api/categories/{leisure}"))
        .send()
        .await;
    assert_eq!(r.status, 204);
    let all = c.get("/api/categories").await;
    let archived: Vec<_> = all
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["archived"] == true)
        .map(|x| x["id"].as_i64().unwrap())
        .collect();
    assert_eq!(archived, vec![leisure, cinema]);
    let r = c
        .client
        .post(&format!("/api/categories/{leisure}/unarchive"))
        .send()
        .await;
    assert_eq!(r.json()["archived"], false);
    assert!(
        c.get("/api/categories")
            .await
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["archived"] == false)
    );
}

#[tokio::test]
async fn categories_are_member_scoped() {
    let c = ctx().await;
    let mine = c.category("Mine", "EXPENSE", None).await;
    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let r = bob
        .put(&format!("/api/categories/{mine}"))
        .json(&json!({"name": "x", "kind": "EXPENSE"}))
        .send()
        .await;
    assert_eq!(r.status, 404);
    let r = bob
        .post("/api/budgets")
        .json(&json!({"categoryId": mine, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(r.status, 404);
}

#[tokio::test]
async fn settings_are_created_on_first_read_and_validated() {
    let c = ctx().await;
    let s = c.get("/api/budget/settings").await;
    assert_eq!(
        s,
        json!({"cycleStartDay": 1, "logoFetchEnabled": false, "aiAvailable": false,
        "aiMode": "AUTO_HIGH_CONFIDENCE", "aiConfidenceThreshold": 75,
        "currentCycleStart": "2026-01-01", "currentCycleEnd": "2026-01-31"})
    );
    let rows: i64 =
        picsou::db::query_scalar("SELECT COUNT(*) FROM budget_settings WHERE member_id = $1")
            .bind(c.member)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(rows, 1);
    let r = c
        .client
        .put("/api/budget/settings")
        .json(&json!({"cycleStartDay": 25, "aiMode": "SUGGEST", "aiConfidenceThreshold": 80}))
        .send()
        .await;
    assert_eq!(r.json()["currentCycleStart"], "2025-12-25");
    assert_eq!(r.json()["currentCycleEnd"], "2026-01-24");
    let r = c
        .client
        .put("/api/budget/settings")
        .json(&json!({"cycleStartDay": 29, "aiConfidenceThreshold": 101}))
        .send()
        .await;
    assert_eq!(r.status, 422);
    assert_eq!(
        r.json()["errors"],
        json!({"cycleStartDay": "must be less than or equal to 28",
        "aiMode": "must not be null", "aiConfidenceThreshold": "must be less than or equal to 100"})
    );
    let r = c
        .client
        .put("/api/budget/settings")
        .json(&json!({"aiMode": "SUGGEST"}))
        .header("Accept-Language", "fr")
        .send()
        .await;
    assert_eq!(
        r.json()["errors"]["cycleStartDay"],
        "doit être supérieur ou égal à 1"
    );
}

#[tokio::test]
async fn envelopes_score_the_current_cycle_with_refunds_rollups_and_java_scales() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let snacks = c.category("Snacks", "EXPENSE", Some(food)).await;

    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 400.0}))
        .send()
        .await;
    assert_eq!(r.status, 201);
    let created = r.json();
    assert_eq!(
        (
            num(&created["spent"]),
            num(&created["percent"]),
            num(&created["remaining"])
        ),
        ("0".into(), "0.0000".into(), "400.0".into())
    );
    assert_eq!(created["rollup"], true);
    let id = created["id"].as_i64().unwrap();

    c.tx(&checking, "2026-01-05", "-123.45", "Shop", Some(food))
        .await;
    c.tx(&checking, "2026-01-06", "-100", "Chips", Some(snacks))
        .await;
    c.tx(&checking, "2026-01-07", "20", "Refund", Some(food))
        .await;
    c.tx(&checking, "2025-12-31", "-999", "Last month", Some(food))
        .await;
    let hidden = c.account("Copy", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    c.tx(&hidden, "2026-01-05", "-500", "Dup", Some(food)).await;

    let b = &c.get("/api/budgets").await[0];
    assert_eq!(num(&b["spent"]), "203.45000000");
    assert_eq!(num(&b["monthlyLimit"]), "400.00");
    assert_eq!(num(&b["remaining"]), "196.55000000");
    assert_eq!(num(&b["percent"]), "50.8600");
    assert_eq!(b["overBudget"], false);

    let r = c
        .client
        .put(&format!("/api/budgets/{id}"))
        .json(&json!({"categoryId": food, "monthlyLimit": 150.5}))
        .send()
        .await;
    assert_eq!(num(&r.json()["monthlyLimit"]), "150.5");
    assert_eq!(r.json()["overBudget"], true);

    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": snacks, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "This category's parent already has a budget"
    );
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "A budget already exists for this category"
    );
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": -1}))
        .send()
        .await;
    assert_eq!(
        r.json()["errors"],
        json!({"monthlyLimit": "must be greater than or equal to 0"})
    );

    assert_eq!(
        c.client
            .delete(&format!("/api/budgets/{id}"))
            .send()
            .await
            .status,
        204
    );
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": snacks, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(r.status, 201);
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 10}))
        .send()
        .await;
    assert_eq!(
        r.json()["detail"],
        "A sub-category of this category already has a budget"
    );
    assert_eq!(
        c.client.delete("/api/budgets/424242").send().await.json()["detail"],
        "Budget not found"
    );
}

#[tokio::test]
async fn budget_totals_only_include_the_members_visible_non_neutral_rows() {
    let c = ctx().await;
    let visible = c.account("Visible", AccountType::Checking).await;
    let hidden = c.account("Hidden", AccountType::Checking).await;
    let deleted = c.account("Deleted", AccountType::Savings).await;
    let (_, other) = c.app.create_member("second", "password-1234").await;
    let foreign = accounts::insert(
        &c.app.state.db,
        &NewAccount::new(other, "Other", AccountType::Checking),
        epoch(),
    )
    .await
    .unwrap();
    for account in [&hidden, &deleted, &foreign] {
        c.tx(account, "2026-01-03", "-99", "Excluded", None).await;
    }
    let db = &c.app.state.db;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(db)
        .await
        .unwrap();
    picsou::db::query("UPDATE account SET deleted_at = $1 WHERE id = $2")
        .bind(epoch())
        .bind(deleted.id)
        .execute(db)
        .await
        .unwrap();
    let mut neutral = NewTransaction::new(visible.id, day("2026-01-03"), "Copy", d("-50"));
    neutral.budget_neutral = true;
    transactions::insert(db, &neutral, epoch()).await.unwrap();
    c.tx(&visible, "2026-01-03", "-12.34", "Purchase", None)
        .await;

    for path in ["/api/cashflow", "/api/cashflow/flow"] {
        assert_eq!(num(&c.get(path).await["expense"]), "12.34000000", "{path}");
    }
    let spending = c.get("/api/spending/by-category").await;
    assert_eq!(num(&spending["totalExpense"]), "12.34000000");
    assert_eq!(spending["categories"][0]["count"], 1);
    assert_eq!(
        num(&c.get("/api/allocation").await["totalStock"]),
        "1000.00000000"
    );
}

#[tokio::test]
async fn cashflow_splits_by_sign_excludes_transfers_and_buckets_per_cycle() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let transfer = c.category("Move", "TRANSFER", None).await;
    c.tx(&checking, "2026-01-02", "2000", "Salary", None).await;
    c.tx(&checking, "2026-01-03", "-500", "Rent", None).await;
    c.tx(
        &checking,
        "2026-01-04",
        "-300",
        "To savings",
        Some(transfer),
    )
    .await;
    c.tx(&checking, "2025-12-10", "-50", "December", None).await;

    let cf = c.get("/api/cashflow").await;
    assert_eq!(
        (cf["from"].clone(), cf["to"].clone()),
        (json!("2026-01-01"), json!("2026-01-31"))
    );
    assert_eq!(
        (num(&cf["income"]), num(&cf["expense"]), num(&cf["net"])),
        (
            "2000.00000000".into(),
            "500.00000000".into(),
            "1500.00000000".into()
        )
    );
    assert_eq!(cf["series"].as_array().unwrap().len(), 1);
    assert_eq!(cf["series"][0]["label"], "2026-01");

    let past = c.get("/api/cashflow?period=CYCLE&anchor=2025-12-20").await;
    assert_eq!(past["from"], "2025-12-01");
    assert_eq!(num(&past["expense"]), "50.00000000");
    let ytd = c.get("/api/cashflow?period=YTD&anchor=2025-12-31").await;
    assert_eq!(
        (ytd["from"].clone(), ytd["to"].clone()),
        (json!("2025-01-01"), json!("2025-12-31"))
    );
    assert_eq!(ytd["series"].as_array().unwrap().len(), 12);

    let r = c.client.get("/api/cashflow?period=MONTH").send().await;
    assert_eq!(
        (r.status.as_u16(), r.json()["detail"].clone()),
        (400, json!("Failed to convert 'period' with value: 'MONTH'"))
    );
    let r = c.client.get("/api/cashflow?anchor=nope").send().await;
    assert_eq!(
        r.json()["detail"],
        "Failed to convert 'anchor' with value: 'nope'"
    );
}

#[tokio::test]
async fn flow_balances_the_hub_with_savings_and_unspent() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let livret = c.account("Livret A", AccountType::LivretA).await;
    let transfer = c.category("Move", "TRANSFER", None).await;
    let salary = c.category("Pay", "INCOME", None).await;
    c.tx(&checking, "2026-01-02", "2000", "Salary", Some(salary))
        .await;
    c.tx(&checking, "2026-01-03", "-500", "Rent", None).await;
    c.tx(&checking, "2026-01-04", "-300", "To livret", Some(transfer))
        .await;
    c.tx(
        &livret,
        "2026-01-04",
        "300",
        "From checking",
        Some(transfer),
    )
    .await;

    let f = c.get("/api/cashflow/flow").await;
    let types: Vec<_> = f["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        types,
        vec!["INCOME", "HUB", "EXPENSE", "SAVINGS", "UNSPENT"]
    );
    assert_eq!(f["nodes"][3]["key"], format!("acct:{}", livret.id));
    assert_eq!(f["nodes"][3]["assetClass"], "SAVINGS");
    assert_eq!(f["nodes"][2]["key"], "__expense_uncat__");
    assert!(f["nodes"][1].get("label").is_none());
    assert_eq!(num(&f["saved"]), "300.00000000");
    assert_eq!(num(&f["transferredOut"]), "0");
    let unspent = f["links"].as_array().unwrap().last().unwrap();
    assert_eq!(num(&unspent["value"]), "1200.00000000");

    let empty = c.get("/api/cashflow/flow?anchor=2024-06-01").await;
    assert_eq!(empty["nodes"], json!([]));
    assert_eq!(num(&empty["income"]), "0");
}

#[tokio::test]
async fn flow_balances_multi_livret_withdrawal_and_deposit_with_negative_net() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let ldds = c.account("LDDS", AccountType::Ldds).await;
    let lep = c.account("LEP", AccountType::Lep).await;
    let transfer = c.category("Move", "TRANSFER", None).await;
    let salary = c.category("Pay", "INCOME", None).await;
    let housing = c.category("Housing", "EXPENSE", None).await;

    c.tx(&checking, "2026-01-02", "2400", "Salary", Some(salary))
        .await;
    c.tx(&checking, "2026-01-05", "-2550.25", "Rent", Some(housing))
        .await;
    c.tx(&ldds, "2026-01-10", "-1500", "To checking", Some(transfer))
        .await;
    c.tx(&checking, "2026-01-10", "1500", "LDDS", Some(transfer))
        .await;
    c.tx(&checking, "2026-01-12", "-800", "To LEP", Some(transfer))
        .await;
    c.tx(&lep, "2026-01-12", "800", "Checking", Some(transfer))
        .await;

    let f = c.get("/api/cashflow/flow").await;
    let types: Vec<_> = f["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["type"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        types,
        vec![
            "INCOME",
            "WITHDRAWAL",
            "HUB",
            "EXPENSE",
            "SAVINGS",
            "UNSPENT"
        ]
    );
    assert_eq!(f["nodes"][1]["key"], format!("acct:{}", ldds.id));
    assert_eq!(f["nodes"][1]["assetClass"], "SAVINGS");
    assert_eq!(f["nodes"][4]["key"], format!("acct:{}", lep.id));
    assert_eq!(f["nodes"][4]["assetClass"], "SAVINGS");

    assert_eq!(d(&num(&f["income"])), d("2400"));
    assert_eq!(d(&num(&f["expense"])), d("2550.25"));
    assert_eq!(d(&num(&f["net"])), d("-150.25"));
    assert_eq!(d(&num(&f["withdrawn"])), d("1500"));
    assert_eq!(d(&num(&f["saved"])), d("800"));
    assert_eq!(d(&num(&f["transferredIn"])), d("0"));
    assert_eq!(d(&num(&f["transferredOut"])), d("0"));

    let links = f["links"].as_array().unwrap();
    let into_hub: Decimal = links
        .iter()
        .filter(|l| l["target"].as_u64() == Some(2))
        .map(|l| d(&num(&l["value"])))
        .sum();
    let out_of_hub: Decimal = links
        .iter()
        .filter(|l| l["source"].as_u64() == Some(2))
        .map(|l| d(&num(&l["value"])))
        .sum();
    assert_eq!(into_hub, d("3900"));
    assert_eq!(out_of_hub, d("3900"));
    let unspent = links.last().unwrap();
    assert_eq!(d(&num(&unspent["value"])), d("549.75"));
}

#[tokio::test]
async fn flow_caps_expense_nodes_and_rolls_the_tail_into_more() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for i in 1..=10 {
        let cat = c.category(&format!("C{i}"), "EXPENSE", None).await;
        c.tx(
            &checking,
            "2026-01-05",
            &format!("-{}", i * 10),
            "x",
            Some(cat),
        )
        .await;
    }
    let f = c.get("/api/cashflow/flow").await;
    let expense: Vec<_> = f["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["type"] == "EXPENSE")
        .collect();
    assert_eq!(expense.len(), 8);
    assert_eq!(expense[7]["key"], "__expense_more__");
    let more = f["links"]
        .as_array()
        .unwrap()
        .iter()
        .find(|l| l["target"].as_u64() == Some(1 + 1 + 7))
        .unwrap();
    assert_eq!(num(&more["value"]), "60.00000000");
}

#[tokio::test]
async fn spending_ranks_leaves_with_parents_and_drills_a_subtree() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let snacks = c.category("Snacks", "EXPENSE", Some(food)).await;
    let drinks = c.category("Drinks", "EXPENSE", Some(food)).await;
    c.tx(&checking, "2026-01-05", "-30", "a", Some(food)).await;
    c.tx(&checking, "2026-01-06", "-60", "b", Some(snacks))
        .await;
    c.tx(&checking, "2026-01-07", "-10", "c", None).await;
    c.tx(&checking, "2026-01-08", "50", "income", None).await;

    let s = c.get("/api/spending/by-category").await;
    assert_eq!(num(&s["totalExpense"]), "100.00000000");
    let cats = s["categories"].as_array().unwrap();
    assert_eq!(cats.len(), 3);
    assert_eq!(cats[0]["categoryId"], snacks);
    assert_eq!(cats[0]["parentId"], food);
    assert_eq!(num(&cats[0]["share"]), "0.6000");
    assert!(cats[1].get("parentId").is_none());
    assert!(cats[2].get("categoryId").is_none());

    let detail = c.get(&format!("/api/spending/category/{food}")).await;
    assert_eq!(num(&detail["total"]), "-90.00000000");
    assert_eq!(detail["count"], 2);
    assert_eq!(detail["transactions"][0]["categoryName"], "Snacks");
    let children = detail["children"].as_array().unwrap();
    assert_eq!(children[0]["categoryId"], snacks);
    assert_eq!(
        (num(&children[1]["total"]), children[1]["count"].clone()),
        ("0".into(), json!(0))
    );
    assert_eq!(children[1]["categoryId"], drinks);
    assert_eq!(
        c.client
            .get("/api/spending/category/999999")
            .send()
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn allocation_caps_pockets_at_the_parent_balance_and_skips_excluded_parents() {
    let c = ctx().await;
    let wallet = c.account("Wallet", AccountType::Checking).await;
    let other = c.account("Other", AccountType::Other).await;
    // The two savings pockets exceed the wallet's balance. The third belongs to a class
    // outside the allocation and cannot add stock of its own.
    for (name, parent) in [("A", wallet.id), ("B", wallet.id), ("C", other.id)] {
        let mut pocket = NewAccount::new(c.member, name, AccountType::Savings);
        pocket.current_balance = d("700");
        pocket.parent_account_id = Some(parent);
        accounts::insert(&c.app.state.db, &pocket, epoch())
            .await
            .unwrap();
    }

    let allocation = c.get("/api/allocation").await;
    assert_eq!(d(&num(&allocation["totalStock"])), d("1000"));
    let stock = &allocation["stock"];
    assert_eq!(stock[1]["assetClass"], "SAVINGS");
    assert_eq!(d(&num(&stock[1]["amount"])), d("1000"));
}

#[tokio::test]
async fn allocation_groups_stock_by_class_and_counts_incoming_transfers() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let livret = c.account("Livret", AccountType::LivretA).await;
    c.account("House", AccountType::RealEstate).await;
    let transfer = c.category("Move", "TRANSFER", None).await;
    c.tx(&checking, "2026-01-04", "-300", "out", Some(transfer))
        .await;
    c.tx(&livret, "2026-01-04", "300", "in", Some(transfer))
        .await;
    c.tx(&livret, "2026-01-05", "200", "in", Some(transfer))
        .await;
    let a = c.get("/api/allocation").await;
    let classes: Vec<_> = a["stock"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["assetClass"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(classes, vec!["CURRENT", "SAVINGS"]);
    assert_eq!(num(&a["stock"][0]["percent"]), "50.00");
    assert_eq!(a["contributions"].as_array().unwrap().len(), 1);
    assert_eq!(num(&a["totalContributions"]), "500.00000000");
    assert_eq!(a["contributions"][0]["accountId"], livret.id);
}

#[tokio::test]
async fn a_learned_rule_is_found_again_whatever_the_case_of_its_accents() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let upper = c
        .tx(&checking, "2026-01-02", "-12.00", "ÉPICERIE DU COIN", None)
        .await;
    let lower = c
        .tx(&checking, "2026-01-03", "-8.00", "épicerie du coin", None)
        .await;

    for id in [upper, lower] {
        let r = c
            .client
            .put(&format!("/api/transactions/{id}/category"))
            .json(&json!({"categoryId": food, "createRule": true}))
            .send()
            .await;
        assert_eq!(r.status, 204);
    }

    let rules = c.get("/api/categorization-rules").await;
    assert_eq!(rules.as_array().unwrap().len(), 1, "{rules}");
}

#[tokio::test]
async fn manual_categorization_learns_a_rule_and_never_overrides_a_manual_choice() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let subs = c.category("Subs", "EXPENSE", None).await;
    let other = c.category("Other", "EXPENSE", None).await;
    let first = c
        .tx(&checking, "2026-01-02", "-9.99", "NETFLIX", None)
        .await;
    let second = c
        .tx(&checking, "2026-01-03", "-9.99", "NETFLIX", None)
        .await;
    let manual = c
        .tx(&checking, "2026-01-04", "-9.99", "NETFLIX", None)
        .await;
    let r = c
        .client
        .put(&format!("/api/transactions/{manual}/category"))
        .json(&json!({"categoryId": other}))
        .send()
        .await;
    assert_eq!(r.status, 204);

    let r = c
        .client
        .put(&format!("/api/transactions/{first}/category"))
        .json(&json!({"categoryId": subs, "createRule": true}))
        .send()
        .await;
    assert_eq!(r.status, 204);
    let rules = c.get("/api/categorization-rules").await;
    assert_eq!(rules[0]["source"], "AUTO");
    assert_eq!(rules[0]["matchType"], "COUNTERPARTY");
    let tx_cat = |id: i64| {
        let db = c.app.state.db.clone();
        async move {
            picsou::db::query_scalar::<Option<i64>>(
                "SELECT category_id FROM \"transaction\" WHERE id = $1",
            )
            .bind(id)
            .fetch_one(&db)
            .await
            .unwrap()
        }
    };
    assert_eq!(tx_cat(second).await, Some(subs));
    assert_eq!(tx_cat(manual).await, Some(other));
    assert!(
        c.get("/api/transactions/uncategorized")
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    let r = c
        .client
        .put("/api/transactions/999999/category")
        .json(&json!({"categoryId": subs}))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "Transaction not found");
    let r = c
        .client
        .put(&format!("/api/transactions/{first}/category"))
        .json(&json!({}))
        .send()
        .await;
    assert_eq!(
        r.json()["errors"],
        json!({"categoryId": "must not be null"})
    );
}

#[tokio::test]
async fn a_null_category_puts_the_operation_back_among_the_ones_to_categorize() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let id = c
        .tx(&checking, "2026-01-02", "-12.00", "EPICERIE", None)
        .await;
    let put = |body: Value| {
        let client = &c.client;
        async move {
            client
                .put(&format!("/api/transactions/{id}/category"))
                .json(&body)
                .send()
                .await
        }
    };
    let inbox_ids = || async {
        c.get("/api/transactions/uncategorized")
            .await
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_i64().unwrap())
            .collect::<Vec<_>>()
    };

    assert_eq!(put(json!({"categoryId": food})).await.status, 204);
    assert!(inbox_ids().await.is_empty());

    assert_eq!(put(json!({"categoryId": null})).await.status, 204);
    assert_eq!(inbox_ids().await, vec![id]);
    let (category, manual) = picsou::db::query_as::<(Option<i64>, bool)>(
        "SELECT category_id, category_manual FROM \"transaction\" WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(
        (category, manual),
        (None, false),
        "the rules may file it again"
    );

    // A rule needs a category; leaving the field out is still refused.
    let r = put(json!({"categoryId": null, "createRule": true})).await;
    assert_eq!(
        r.json()["errors"],
        json!({"categoryId": "must not be null"})
    );
    let r = put(json!({"createRule": false})).await;
    assert_eq!(
        r.json()["errors"],
        json!({"categoryId": "must not be null"})
    );
    assert!(
        c.get("/api/categorization-rules")
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Another member cannot clear it.
    assert_eq!(put(json!({"categoryId": food})).await.status, 204);
    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let r = bob
        .put(&format!("/api/transactions/{id}/category"))
        .json(&json!({"categoryId": null}))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "Transaction not found");
    assert!(inbox_ids().await.is_empty());
}

#[tokio::test]
async fn rules_crud_preview_and_recategorize() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    c.tx(&checking, "2026-01-02", "-12", "CARREFOUR CITY 12", None)
        .await;
    c.tx(&checking, "2026-01-03", "-5", "Bakery", None).await;

    let p = c
        .client
        .post("/api/categorization-rules/preview")
        .json(&json!({"matchType": "KEYWORD", "pattern": "  carrefour "}))
        .send()
        .await
        .json();
    assert_eq!(p["matchCount"], 1);
    assert_eq!(p["transactions"][0]["date"], "2026-01-02");

    let r = c.client.post("/api/categorization-rules").json(&json!({"matchType": "KEYWORDS_ALL", "pattern": " city carrefour ", "categoryId": food})).send().await;
    assert_eq!(r.status, 201);
    let rule = r.json();
    assert_eq!(
        (
            rule["pattern"].clone(),
            rule["priority"].clone(),
            rule["source"].clone()
        ),
        (json!("city carrefour"), json!(0), json!("USER"))
    );
    let id = rule["id"].as_i64().unwrap();
    let r = c
        .client
        .post("/api/categorization-rules/recategorize")
        .send()
        .await
        .json();
    assert_eq!(r, json!({"categorized": 1}));
    assert_eq!(
        c.get("/api/transactions/uncategorized")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let r = c.client.put(&format!("/api/categorization-rules/{id}")).json(&json!({"matchType": "KEYWORD", "pattern": "bakery", "categoryId": food, "priority": 5})).send().await;
    assert_eq!(r.json()["priority"], 5);
    assert_eq!(
        c.client
            .delete(&format!("/api/categorization-rules/{id}"))
            .send()
            .await
            .status,
        204
    );
    let r = c
        .client
        .delete(&format!("/api/categorization-rules/{id}"))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "Categorization rule not found");
    let r = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"pattern": ""}))
        .send()
        .await;
    assert_eq!(r.status, 422);
}

/// The member files a row, creates the rule and ticks a similar one, while a run that has just
/// filed that one elsewhere is not committed yet.
#[tokio::test]
async fn a_ticked_row_takes_the_members_category_over_a_run_in_progress() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let other = c.category("Other", "EXPENSE", None).await;
    let filed = c
        .tx(&checking, "2026-01-10", "-12", "SYNTHETIC SHOP", None)
        .await;
    let ticked = c
        .tx(&checking, "2026-01-05", "-50", "SYNTHETIC STORE", None)
        .await;

    let mut run = c.app.state.db.begin().await.unwrap();
    picsou::db::query("UPDATE \"transaction\" SET category_id = $2 WHERE id = $1")
        .bind(ticked)
        .bind(other)
        .execute(&mut run)
        .await
        .unwrap();
    let path = format!("/api/transactions/{filed}/category");
    let body = json!({
        "categoryId": food,
        "createRule": true,
        "rulePattern": "synthetic",
        "ruleMatchType": "KEYWORD",
        "applyToTransactionIds": [ticked]
    });
    let (response, ()) = tokio::join!(c.client.put(&path).json(&body).send(), async {
        c.app.wait_for_blocked(1).await;
        run.commit().await.unwrap();
    });
    assert_eq!(response.status, 204, "{}", response.text());

    let rows = c
        .get(&format!("/api/accounts/{}/transactions", checking.id))
        .await;
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == ticked)
        .unwrap();
    assert_eq!(row["categoryId"], food, "the member ticked this row");
}

/// The member runs the rules again from the "to categorize" page, and files a row by hand while
/// they run.
#[tokio::test]
async fn a_row_filed_by_hand_while_the_rules_run_keeps_the_members_category() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let gifts = c.category("Gifts", "EXPENSE", None).await;
    let rule = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"matchType": "KEYWORD", "pattern": "synthetic", "categoryId": food}))
        .send()
        .await;
    assert_eq!(rule.status, 201, "{}", rule.text());
    // The rules go through the newest row first.
    let newest = c
        .tx(&checking, "2026-01-10", "-12", "SYNTHETIC SHOP", None)
        .await;
    let present = c
        .tx(&checking, "2026-01-05", "-50", "SYNTHETIC STORE", None)
        .await;

    // Another write holds the newest row for a moment: the rules have read every row by then.
    let mut busy = c.app.state.db.begin().await.unwrap();
    picsou::db::query("UPDATE \"transaction\" SET description = description WHERE id = $1")
        .bind(newest)
        .execute(&mut busy)
        .await
        .unwrap();
    let sqlite = c.app.state.db.is_sqlite();
    let filed = tokio::sync::Notify::new();
    let (run, by_hand, ()) = tokio::join!(
        c.client
            .post("/api/categorization-rules/recategorize")
            .send(),
        async {
            c.app.wait_for_blocked(1).await;
            let response = c
                .client
                .put(&format!("/api/transactions/{present}/category"))
                .json(&json!({"categoryId": gifts}))
                .send()
                .await;
            filed.notify_one();
            response
        },
        async {
            if sqlite {
                // One writer: the member's request waits for this one too.
                c.app.wait_for_blocked(2).await;
            } else {
                filed.notified().await;
            }
            busy.commit().await.unwrap();
        },
    );
    assert_eq!(run.status, 200, "{}", run.text());
    assert_eq!(by_hand.status, 204, "{}", by_hand.text());

    let rows = c
        .get(&format!("/api/accounts/{}/transactions", checking.id))
        .await;
    let row = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == present)
        .unwrap();
    assert_eq!(row["categoryId"], gifts, "the member said it was a gift");
}

/// "No category" in the edit form of a manual transaction sends `null`: the category goes, and no
/// automatic pass files the row again. A request without the field says nothing of the category.
#[tokio::test]
async fn clearing_the_category_of_a_manual_transaction_lasts() {
    let c = ctx().await;
    // Seeds the default categories, which the AI job needs.
    c.get("/api/categories").await;
    let account = c
        .client
        .post("/api/accounts")
        .json(&json!({"name": "Cash", "type": "CHECKING", "currency": "EUR", "isManual": true, "currentBalance": 0}))
        .send()
        .await
        .json()["id"]
        .as_i64()
        .unwrap();
    let food = c.category("Food", "EXPENSE", None).await;
    let rule = json!({"matchType": "KEYWORD", "pattern": "synthetic", "categoryId": food});
    let created = c
        .client
        .post("/api/categorization-rules")
        .json(&rule)
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let entry = json!({"date": "2018-01-01", "description": "SYNTHETIC SHOP", "amount": -10, "txType": "WITHDRAWAL"});
    let path = format!("/api/accounts/{account}/transactions");
    let added = c.client.post(&path).json(&entry).send().await;
    assert_eq!(added.status, 201, "{}", added.text());
    assert_eq!(added.json()["categoryId"], food, "filed by the rule");
    let id = added.json()["id"].as_i64().unwrap();
    let edit = |body: Value| {
        let request = c.client.put(&format!("{path}/{id}")).json(&body);
        async move {
            let edited = request.send().await;
            assert_eq!(edited.status, 200, "{}", edited.text());
            edited.json()
        }
    };

    assert_eq!(edit(entry.clone()).await["categoryId"], food);

    let mut cleared = entry.clone();
    cleared["categoryId"] = Value::Null;
    assert_eq!(edit(cleared).await["categoryId"], Value::Null);

    // A later edit that leaves the field out, then every pass the member can start.
    assert_eq!(edit(entry).await["categoryId"], Value::Null);
    let preview = c
        .client
        .post("/api/categorization-rules/preview")
        .json(&rule)
        .send()
        .await
        .json();
    assert_eq!(preview["matchCount"], 0, "{preview}");
    let run = c
        .client
        .post("/api/categorization-rules/recategorize")
        .send()
        .await;
    assert_eq!(run.status, 200, "{}", run.text());
    let rows = c.get(&path).await;
    assert_eq!(rows[0]["categoryId"], Value::Null, "{rows}");

    // The AI is asked about the other row only.
    let checking = c.account("Courant", AccountType::Checking).await;
    c.tx(&checking, "2018-01-01", "-10", "OTHER SHOP", None)
        .await;
    let job = c
        .client
        .post("/api/transactions/categorize-ai")
        .send()
        .await
        .json();
    assert_eq!(job["total"], 1, "{job}");
}

#[tokio::test]
async fn search_skips_hidden_accounts_unless_asked_and_requires_the_range() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let hidden = c.account("Hidden", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    c.tx(&checking, "2026-01-02", "-1", "a", None).await;
    c.tx(&hidden, "2026-01-03", "-2", "b", None).await;
    let all = c
        .get("/api/transactions?from=2026-01-01&to=2026-01-31")
        .await;
    assert_eq!(all.as_array().unwrap().len(), 1);
    let one = c
        .get(&format!(
            "/api/transactions?from=2026-01-01&to=2026-01-31&accountId={}",
            hidden.id
        ))
        .await;
    assert_eq!(one[0]["accountName"], "Hidden");
    let r = c.client.get("/api/transactions?to=2026-01-31").send().await;
    assert_eq!(
        (r.status.as_u16(), r.json()["detail"].clone()),
        (400, json!("Required parameter 'from' is not present."))
    );
}

/// #838: a hidden account (often a second connector's copy of a bank account) counts nowhere in
/// the budget, so its rows stay out of the review queue, the rule preview and the rule pass.
#[tokio::test]
async fn categorization_queue_leaves_hidden_accounts_out() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let hidden = c.account("Copy", AccountType::Checking).await;
    picsou::db::query("UPDATE account SET hidden = true WHERE id = $1")
        .bind(hidden.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let visible_row = c
        .tx(&checking, "2026-01-02", "-12", "CARREFOUR CITY", None)
        .await;
    let hidden_row = c
        .tx(&hidden, "2026-01-02", "-12", "CARREFOUR CITY", None)
        .await;
    let food = c.category("Food", "EXPENSE", None).await;

    let queue = c.get("/api/transactions/uncategorized").await;
    let ids: Vec<i64> = queue
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![visible_row]);

    let p = c
        .client
        .post("/api/categorization-rules/preview")
        .json(&json!({"matchType": "KEYWORD", "pattern": "carrefour"}))
        .send()
        .await
        .json();
    assert_eq!(p["matchCount"], 1);
    assert_eq!(p["transactions"][0]["id"], visible_row);

    let r = c
        .client
        .post("/api/categorization-rules")
        .json(&json!({"matchType": "KEYWORD", "pattern": "carrefour", "categoryId": food}))
        .send()
        .await;
    assert_eq!(r.status, 201);
    let r = c
        .client
        .post("/api/categorization-rules/recategorize")
        .send()
        .await
        .json();
    assert_eq!(r, json!({"categorized": 1}));
    let hidden_category: Option<i64> =
        picsou::db::query_scalar("SELECT category_id FROM \"transaction\" WHERE id = $1")
            .bind(hidden_row)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(hidden_category, None);
}

#[tokio::test]
async fn recategorize_recomputes_stale_masked_card_merchant_labels() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;

    let mut bakery = NewTransaction::new(
        checking.id,
        day("2026-01-05"),
        "  CB BOULANGERIE X   FACT 300926\n123456******7",
        d("-6.50"),
    );
    bakery.merchant_label = Some("7".to_owned());
    let bakery_id = transactions::insert(&c.app.state.db, &bakery, epoch())
        .await
        .unwrap()
        .id;

    let mut market = NewTransaction::new(
        checking.id,
        day("2026-01-06"),
        "  CB CARREFOUR MARKET   FACT 300926\n123456******7",
        d("-42.00"),
    );
    market.merchant_label = Some("7".to_owned());
    let market_id = transactions::insert(&c.app.state.db, &market, epoch())
        .await
        .unwrap()
        .id;

    let r = c
        .client
        .post("/api/categorization-rules/recategorize")
        .send()
        .await;
    assert_eq!(r.status, 200);

    for (id, label, has_brand) in [
        (bakery_id, "Boulangerie X Fact", false),
        (market_id, "Carrefour Market Fact", true),
    ] {
        let (stored_label, brand): (Option<String>, Option<i64>) = picsou::db::query_as(
            "SELECT merchant_label, merchant_brand_id FROM \"transaction\" WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&c.app.state.db)
        .await
        .unwrap();
        assert_eq!(stored_label.as_deref(), Some(label));
        assert_eq!(brand.is_some(), has_brand, "{label}");
    }
}

#[tokio::test]
async fn recurring_series_lifecycle_calendar_and_activity() {
    let c = ctx().await;
    let r = c.client.post("/api/recurring").json(&json!({"label": " Gym ", "expectedAmount": -29.999, "cadence": "MONTHLY", "nextDueDate": "2026-01-20"})).send().await;
    assert_eq!(r.status, 201);
    let s = r.json();
    assert_eq!(
        (
            s["label"].clone(),
            s["status"].clone(),
            s["runtimeStatus"].clone()
        ),
        (json!("Gym"), json!("CONFIRMED"), json!("SCHEDULED"))
    );
    assert_eq!(num(&s["expectedAmount"]), "-29.999");
    let id = s["id"].as_i64().unwrap();
    let list = c.get("/api/recurring").await;
    assert_eq!(num(&list[0]["expectedAmount"]), "-30.00");
    assert_eq!(list[0]["runtimeStatus"], "DUE_SOON");

    let cal = c.get("/api/recurring/calendar?horizonDays=60").await;
    let dues: Vec<_> = cal
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["dueDate"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(dues, vec!["2026-01-20", "2026-02-20"]);

    let card = c.account("Amex", AccountType::CreditCard).await;
    picsou::db::query("UPDATE account SET payment_due_date = '2026-01-25', payment_due_amount = 120.5 WHERE id = $1").bind(card.id).execute(&c.app.state.db).await.unwrap();
    let cal = c.get("/api/recurring/calendar").await;
    assert_eq!(cal[1]["seriesId"], -card.id);
    assert_eq!(cal[1]["creditCardPayment"], true);
    assert_eq!(num(&cal[1]["expectedAmount"]), "-120.50000000");

    let r = c
        .client
        .post(&format!("/api/recurring/{id}/ignore"))
        .send()
        .await;
    assert_eq!(r.json()["status"], "IGNORED");
    assert_eq!(c.get("/api/recurring?status=CONFIRMED").await, json!([]));
    assert_eq!(
        c.client
            .get("/api/recurring?status=NOPE")
            .send()
            .await
            .status,
        400
    );
    assert_eq!(
        c.client
            .delete(&format!("/api/recurring/{id}"))
            .send()
            .await
            .status,
        204
    );
    let r = c
        .client
        .post(&format!("/api/recurring/{id}/confirm"))
        .send()
        .await;
    assert_eq!(r.json()["detail"], "Recurring series not found");
    let r = c
        .client
        .post("/api/recurring")
        .json(&json!({"label": ""}))
        .send()
        .await;
    assert_eq!(
        r.json()["errors"],
        json!({"label": "must not be blank", "expectedAmount": "must not be null", "cadence": "must not be null"})
    );
}

#[tokio::test]
async fn detection_auto_confirms_a_fixed_monthly_series_and_never_resurrects_an_ignored_one() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for date in ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"] {
        c.tx(&checking, date, "-15.99", "SPOTIFY", None).await;
    }
    for (date, amount) in [
        ("2025-10-10", "-80"),
        ("2025-11-10", "-100"),
        ("2025-12-10", "-110"),
        ("2026-01-10", "-95"),
    ] {
        c.tx(&checking, date, amount, "EDF", None).await;
    }
    c.tx(&checking, "2026-01-02", "-3", "Once", None).await;
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 2}));
    let list = c.get("/api/recurring").await;
    let spotify = list
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["label"] == "SPOTIFY")
        .unwrap();
    assert_eq!(
        (
            spotify["status"].clone(),
            spotify["autoConfirmed"].clone(),
            spotify["cadence"].clone()
        ),
        (json!("CONFIRMED"), json!(true), json!("MONTHLY"))
    );
    assert_eq!(spotify["nextDueDate"], "2026-02-05");
    assert_eq!(num(&spotify["confidence"]), "0.904");
    let edf = list
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["label"] == "EDF")
        .unwrap();
    assert_eq!(
        (edf["status"].clone(), edf["variable"].clone()),
        (json!("SUGGESTED"), json!(true))
    );

    let feed = c.get("/api/recurring/activity").await;
    assert_eq!(feed[0]["type"], "AUTO_CONFIRMED");
    let id = spotify["id"].as_i64().unwrap();
    let undone = c
        .client
        .post(&format!("/api/recurring/{id}/undo"))
        .send()
        .await
        .json();
    assert_eq!(
        (undone["status"].clone(), undone["autoConfirmed"].clone()),
        (json!("IGNORED"), json!(false))
    );
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 1}));
    let linked: i64 = picsou::db::query_scalar(
        "SELECT COUNT(*) FROM \"transaction\" WHERE recurring_series_id = $1",
    )
    .bind(id)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(linked, 4);
}

#[tokio::test]
async fn detection_falls_back_to_description_without_merchant_label_or_counterparty() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;

    for (date, description) in [
        ("2025-09-05", "PRLV SEPA NAVIGO 05/09/2025 1001"),
        ("2025-10-05", "PRLV SEPA NAVIGO 05/10/2025 1002"),
        ("2025-11-05", "PRLV SEPA NAVIGO 05/11/2025 1003"),
        ("2025-12-05", "PRLV SEPA NAVIGO 05/12/2025 1004"),
    ] {
        let row = NewTransaction::new(checking.id, day(date), description, d("-86.40"));
        transactions::insert(&c.app.state.db, &row, epoch())
            .await
            .unwrap();
    }

    for (date, description) in [
        ("2025-10-12", "CB 12/10/2025 123456******7"),
        ("2025-11-12", "CB 12/11/2025 123456******7"),
        ("2025-12-12", "CB 12/12/2025 123456******7"),
    ] {
        let row = NewTransaction::new(checking.id, day(date), description, d("-12.00"));
        transactions::insert(&c.app.state.db, &row, epoch())
            .await
            .unwrap();
    }

    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 1}));

    let list = c.get("/api/recurring").await;
    let rows = list.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let navigo = &rows[0];
    assert_eq!(navigo["label"], "Navigo");
    assert!(navigo.get("counterparty").is_none());
    assert_eq!(
        (
            navigo["status"].clone(),
            navigo["autoConfirmed"].clone(),
            navigo["cadence"].clone()
        ),
        (json!("CONFIRMED"), json!(true), json!("MONTHLY"))
    );
    assert_eq!(navigo["lastSeenDate"], "2025-12-05");
    assert_eq!(navigo["nextDueDate"], "2026-01-05");
    let id = navigo["id"].as_i64().unwrap();

    let linked: i64 = picsou::db::query_scalar(
        "SELECT COUNT(*) FROM \"transaction\" WHERE recurring_series_id = $1",
    )
    .bind(id)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(linked, 4);

    let mut enriched = NewTransaction::new(
        checking.id,
        day("2026-01-05"),
        "NAVIGO PASS JANVIER",
        d("-86.40"),
    );
    enriched.merchant_label = Some("Navigo".to_owned());
    transactions::insert(&c.app.state.db, &enriched, epoch())
        .await
        .unwrap();

    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 1}));
    let list = c.get("/api/recurring").await;
    let rows = list.as_array().unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["id"], id);
    assert_eq!(rows[0]["lastSeenDate"], "2026-01-05");
    assert_eq!(rows[0]["nextDueDate"], "2026-02-05");
    let linked: i64 = picsou::db::query_scalar(
        "SELECT COUNT(*) FROM \"transaction\" WHERE recurring_series_id = $1",
    )
    .bind(id)
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(linked, 5);

    let undone = c
        .client
        .post(&format!("/api/recurring/{id}/undo"))
        .send()
        .await
        .json();
    assert_eq!(
        (undone["status"].clone(), undone["autoConfirmed"].clone()),
        (json!("IGNORED"), json!(false))
    );
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 0}));

    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    assert_eq!(bob.get("/api/recurring").send().await.json(), json!([]));
}

impl Ctx {
    /// Payments the bank describes without naming the payee apart, enriched as an import does.
    async fn described(&self, account: &Account, amount: &str, rows: &[(&str, &str)]) {
        for (date, description) in rows {
            let mut row = NewTransaction::new(account.id, day(date), *description, d(amount));
            row.merchant_label = Some(picsou::ledger::merchants::normalize(
                None,
                Some(description),
            ));
            transactions::insert(&self.app.state.db, &row, epoch())
                .await
                .unwrap();
        }
    }

    /// Runs the detection, then reads each series as (id, label, status), oldest first.
    async fn detected(&self) -> Vec<(i64, String, String)> {
        let r = self.client.post("/api/recurring/detect").send().await;
        assert_eq!(r.status, 200, "{}", r.text());
        let mut series: Vec<_> = self
            .get("/api/recurring")
            .await
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                let text = |field: &str| s[field].as_str().unwrap().to_owned();
                (s["id"].as_i64().unwrap(), text("label"), text("status"))
            })
            .collect();
        series.sort();
        series
    }

    /// How many payments with this text are linked to the series.
    async fn linked(&self, series: i64, text: &str) -> i64 {
        picsou::db::query_scalar(
            "SELECT COUNT(*) FROM \"transaction\" WHERE recurring_series_id = $1 AND description LIKE $2",
        )
        .bind(series)
        .bind(format!("%{text}%"))
        .fetch_one(&self.app.state.db)
        .await
        .unwrap()
    }
}

#[tokio::test]
async fn detection_sees_through_a_reference_that_changes_every_month() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    c.described(
        &checking,
        "2000",
        &[
            ("2025-10-27", "VIR SEPA ACME PAYROLL OFFICE REMUNERATION DU 10/2025. SERVICE : 123 GESTION : 456-789 1A0000000 PAYES 2025-10-27-00000001 Réf ABCD98Y600000001XYZ"),
            ("2025-11-27", "VIR SEPA ACME PAYROLL OFFICE REMUNERATION DU 11/2025. SERVICE : 123 GESTION : 456-789 1A0000000 PAYES 2025-11-27-00000002 Réf ABCD98Y600000002XYZ"),
            ("2025-12-27", "VIR SEPA ACME PAYROLL OFFICE REMUNERATION DU 12/2025. SERVICE : 123 GESTION : 456-789 1A0000000 PAYES 2025-12-27-00000003 Réf ABCD98Y600000003XYZ"),
        ],
    )
    .await;
    c.described(
        &checking,
        "-30",
        &[
            ("2025-10-05", "PRLV SEPA EXAMPLE TELECOM 04xxxxx000 FR26100000000001 RUM ABCD0O4GOM000"),
            ("2025-11-05", "PRLV SEPA EXAMPLE TELECOM EXAMPLE TELE 04xxxxx000 FR26110000000002 RUM ABCD0O4GOM000"),
            ("2025-12-05", "PRLV SEPA EXAMPLE TELECOM 04xxxxx000 FR26120000000003 RUM ABCD0O4GOM000"),
        ],
    )
    .await;
    c.described(
        &checking,
        "-10",
        &[
            ("2025-10-08", "PRLV SEPA EXAMPLE MOBILE SA Votre abonnement mobile: 06XXXXX000 (fac ture: 5318000001) 4926245FBM001SDT RUM EPCB000000000000000"),
            ("2025-11-08", "PRLV SEPA EXAMPLE MOBILE SA Votre abonnement mobile: 06XXXXX000 (fac ture: 5318000002) 4926245FBM002SDT RUM EPCB000000000000000"),
            ("2025-12-08", "PRLV SEPA EXAMPLE MOBILE SA Votre abonnement mobile: 06XXXXX000 (fac ture: 5318000003) 4926245FBM003SDT RUM EPCB000000000000000"),
        ],
    )
    .await;
    c.described(
        &checking,
        "-50",
        &[
            ("2025-10-12", "VIR SEPA shared account example bank Echeance pret assurance Réf : SCT406180000000000000000001"),
            ("2025-11-12", "VIR SEPA shared account example bank Echeance pret assurance Réf : SCT406180000000000000000002"),
            ("2025-12-12", "VIR SEPA shared account example bank Echeance pret assurance Réf : SCT406180000000000000000003"),
        ],
    )
    .await;

    let mut labels: Vec<String> = c.detected().await.into_iter().map(|s| s.1).collect();
    labels.sort();
    assert_eq!(
        labels,
        [
            "Acme Payroll Office Remuneration Du",
            "Example Mobile Sa Votre Abonnement Mobile",
            "Example Telecom",
            "Shared Account Example Bank Echeance Pret Assurance",
        ]
    );
}

/// Two contracts with one payee share its name, and only their references tell them apart.
#[tokio::test]
async fn contracts_with_one_payee_stay_apart_and_never_share_a_series() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for (day, contract) in [("05", "A100"), ("20", "B200")] {
        let text = format!("PRLV SEPA EXAMPLE ENERGY RUM {contract}");
        let dates = ["2025-10", "2025-11", "2025-12"].map(|month| format!("{month}-{day}"));
        let rows = dates.each_ref().map(|date| (date.as_str(), text.as_str()));
        c.described(&checking, "-40", &rows).await;
    }
    let series = c.detected().await;
    let labels: Vec<&str> = series.iter().map(|s| s.1.as_str()).collect();
    assert_eq!(
        labels,
        ["Example Energy Rum A100", "Example Energy Rum B200"]
    );

    // Both contracts point at one series that bears neither name: one continues it, not both.
    let (kept, dropped) = (series[0].0, series[1].0);
    for sql in [
        "UPDATE \"transaction\" SET recurring_series_id = $1",
        "UPDATE recurring_series SET label = 'Energy' WHERE id = $1",
    ] {
        picsou::db::query(sql)
            .bind(kept)
            .execute(&c.app.state.db)
            .await
            .unwrap();
    }
    let r = c.client.delete(&format!("/api/recurring/{dropped}"));
    assert_eq!(r.send().await.status, 204);
    let series = c.detected().await;
    let labels: Vec<&str> = series.iter().map(|s| s.1.as_str()).collect();
    assert_eq!(labels, ["Energy", "Example Energy Rum B200"]);
    assert_eq!(series[0].0, kept);
}

/// One contract ends and another starts with the same payee, and money goes both ways with a friend:
/// neither is one series.
#[tokio::test]
async fn successive_contracts_and_two_way_transfers_are_not_joined() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let streaming = "PRLV SEPA EXAMPLE PAY 10234567 STREAMING";
    let music = "PRLV SEPA EXAMPLE PAY 10234567 MUSIC";
    let first = ["2025-08-05", "2025-09-05", "2025-10-05"].map(|date| (date, streaming));
    let second = ["2025-11-05", "2025-12-05", "2026-01-05"].map(|date| (date, music));
    c.described(&checking, "-12.99", &first).await;
    c.described(&checking, "-11.99", &second).await;
    for (date, amount, reference) in [
        ("2025-12-01", "500", "AB123"),
        ("2025-12-15", "-500", "AB124"),
        ("2025-12-29", "500", "AB125"),
    ] {
        let text = format!("VIR SEPA JANE EXAMPLE Réf {reference}");
        c.described(&checking, amount, &[(date, text.as_str())])
            .await;
    }
    // One reference carries both directions.
    for (date, amount, reference) in [
        ("2025-10-10", "-500", "A100"),
        ("2025-11-10", "500", "A100"),
        ("2025-12-10", "500", "B200"),
    ] {
        let text = format!("VIR SEPA SAM EXAMPLE RUM {reference}");
        c.described(&checking, amount, &[(date, text.as_str())])
            .await;
    }
    let labels: Vec<String> = c.detected().await.into_iter().map(|s| s.1).collect();
    assert_eq!(labels, ["Example Pay Streaming", "Example Pay Music"]);
}

/// A contract that ends still has a payment or two in the window while the next one goes on.
#[tokio::test]
async fn an_ignored_contract_stays_ignored_while_the_previous_one_leaves_the_window() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let streaming = "PRLV SEPA EXAMPLE PAY 10234567 STREAMING";
    let music = "PRLV SEPA EXAMPLE PAY 10234567 MUSIC";
    let first = ["2025-08-05", "2025-09-05", "2025-10-05"].map(|date| (date, streaming));
    c.described(&checking, "-12.99", &first).await;
    c.described(&checking, "-11.99", &[("2025-11-05", music)])
        .await;
    assert_eq!(c.detected().await.len(), 1);
    let rest = ["2025-12-05", "2026-01-05"].map(|date| (date, music));
    c.described(&checking, "-11.99", &rest).await;
    let series = c.detected().await;
    let (streaming_series, music_series) = (series[0].0, series[1].0);
    let r = c
        .client
        .post(&format!("/api/recurring/{music_series}/ignore"));
    assert_eq!(r.send().await.status, 200);
    let before = c.detected().await;

    picsou::db::query("DELETE FROM \"transaction\" WHERE date = '2025-08-05'")
        .execute(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(c.detected().await, before);
    assert_eq!(c.linked(streaming_series, "STREAMING").await, 2);
    assert_eq!(c.linked(music_series, "MUSIC").await, 3);
    let confirmed = &c.get("/api/recurring?status=CONFIRMED").await[0];
    assert_eq!(confirmed["lastSeenDate"], "2025-10-05");
}

/// Both directions have one name, and only one series can bear it: the one already there, else the
/// one regular alone, else the income.
#[tokio::test]
async fn monthly_transfers_both_ways_with_one_person_keep_one_direction() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let monthly = async |name: &str, amount: &str, dates: [&str; 3]| {
        for date in dates {
            let text = format!("VIR SEPA {name} Réf AB{}", date.replace('-', ""));
            c.described(&checking, amount, &[(date, text.as_str())])
                .await;
        }
    };
    let (tenth, first) = (
        ["2025-10-10", "2025-11-10", "2025-12-10"],
        ["2025-11-01", "2025-12-01", "2026-01-01"],
    );
    monthly("JANE EXAMPLE", "-200", tenth).await;
    monthly("KIM EXAMPLE", "-200", tenth).await;
    assert_eq!(c.detected().await.len(), 2);
    // This income has no reference, so it is regular alone.
    let income = first.map(|date| (date, "VIR SEPA KIM EXAMPLE"));
    c.described(&checking, "500", &income).await;
    // Both are new: the one regular alone comes before the income.
    let expense = tenth.map(|date| (date, "VIR SEPA LEE EXAMPLE"));
    c.described(&checking, "-200", &expense).await;
    monthly("LEE EXAMPLE", "500", first).await;
    monthly("JANE EXAMPLE", "500", first).await;
    monthly("JOHN SAMPLE", "-200", tenth).await;
    monthly("JOHN SAMPLE", "500", first).await;
    let labels: Vec<String> = c.detected().await.into_iter().map(|s| s.1).collect();
    assert_eq!(
        labels,
        ["Jane Example", "Kim Example", "Lee Example", "John Sample"]
    );
    let mut amounts: Vec<(String, String)> = c
        .get("/api/recurring")
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["label"].to_string(), num(&s["expectedAmount"])))
        .collect();
    amounts.sort();
    assert_eq!(
        amounts.iter().map(|a| a.1.as_str()).collect::<Vec<_>>(),
        ["-200.00", "500.00", "-200.00", "-200.00"]
    );
}

/// The label a group gets may change: the series the member renamed or ignored must stay the one.
#[tokio::test]
async fn a_renamed_or_ignored_series_is_continued_when_the_reference_starts_to_change() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let monthly = async |payee: &str, amount: &str, months: &[(&str, &str)]| {
        for (date, reference) in months {
            let text = format!("PRLV SEPA {payee} RUM {reference}");
            c.described(&checking, amount, &[(*date, text.as_str())])
                .await;
        }
    };
    let same = [
        ("2025-08-05", "A100"),
        ("2025-09-05", "A100"),
        ("2025-10-05", "A100"),
    ];
    monthly("EXAMPLE GYM", "-30", &same).await;
    monthly("EXAMPLE PRESS", "-9", &same).await;
    let before = c.detected().await;
    let labels: Vec<&str> = before.iter().map(|s| s.1.as_str()).collect();
    assert_eq!(labels, ["Example Gym Rum A100", "Example Press Rum A100"]);
    let (gym, press) = (before[0].0, before[1].0);
    let renamed = json!({"label": "Sport", "expectedAmount": -30, "cadence": "MONTHLY", "nextDueDate": "2025-11-05"});
    let r = c.client.put(&format!("/api/recurring/{gym}"));
    assert_eq!(r.json(&renamed).send().await.status, 200);
    let r = c.client.post(&format!("/api/recurring/{press}/ignore"));
    assert_eq!(r.send().await.status, 200);
    // Ignored long ago, it was linked only to payments that are now too old to be read.
    picsou::db::query(
        "UPDATE \"transaction\" SET recurring_series_id = NULL WHERE recurring_series_id = $1",
    )
    .bind(press)
    .execute(&c.app.state.db)
    .await
    .unwrap();

    let changing = [("2025-11-05", "B200"), ("2025-12-05", "C300")];
    monthly("EXAMPLE GYM", "-30", &changing).await;
    monthly("EXAMPLE PRESS", "-9", &changing).await;
    let expected = [
        (gym, "Sport".to_owned(), "CONFIRMED".to_owned()),
        (
            press,
            "Example Press Rum A100".to_owned(),
            "IGNORED".to_owned(),
        ),
    ];
    assert_eq!(c.detected().await, expected);
    let sport = c.get("/api/recurring?status=CONFIRMED").await;
    assert_eq!(sport[0]["lastSeenDate"], "2025-12-05");

    // It keeps the new ones, to be known by them later.
    assert_eq!(c.linked(press, "EXAMPLE PRESS").await, 5);

    // Another payee bears the name the member gave: the series stays with its own payments.
    let other = [
        ("2025-10-20", "D100"),
        ("2025-11-20", "E200"),
        ("2025-12-20", "F300"),
    ];
    monthly("SPORT", "-80", &other).await;
    assert_eq!(c.detected().await, expected);
    assert_eq!(c.linked(gym, "EXAMPLE GYM").await, 5);
    assert_eq!(c.linked(gym, "SEPA SPORT").await, 0);
}

/// The member named a payment made through a wallet after the shop, then pays the shop directly.
#[tokio::test]
async fn a_series_that_ended_leaves_its_label_to_the_payee_who_bears_it() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let wallet =
        ["2025-07-05", "2025-08-05", "2025-09-05"].map(|date| (date, "PRLV SEPA EXAMPLE WALLET"));
    c.described(&checking, "-10", &wallet).await;
    let id = c.detected().await[0].0;
    let renamed = json!({"label": "Example Music", "expectedAmount": -10, "cadence": "MONTHLY", "nextDueDate": "2025-10-05"});
    let r = c.client.put(&format!("/api/recurring/{id}")).json(&renamed);
    assert_eq!(r.send().await.status, 200);

    let direct =
        ["2025-10-20", "2025-11-20", "2025-12-20"].map(|date| (date, "PRLV SEPA EXAMPLE MUSIC"));
    c.described(&checking, "-10", &direct).await;
    let series = c.detected().await;
    let labels: Vec<&str> = series.iter().map(|s| s.1.as_str()).collect();
    assert_eq!(labels, ["Example Music", "Example Wallet"]);
    assert_eq!(c.linked(id, "EXAMPLE MUSIC").await, 3);
    assert_eq!(c.detected().await, series, "a second run changes nothing");
}

impl Ctx {
    /// Payments whose reference changes every time, and from one account to the other.
    async fn changing(&self, account: &Account, amount: &str, payee: &str, dates: &[&str]) {
        for (i, date) in dates.iter().enumerate() {
            let text = format!("VIR SEPA {payee} Réf AB{}00{i}", account.id);
            self.described(account, amount, &[(date, text.as_str())])
                .await;
        }
    }

    async fn typed(
        &self,
        label: &str,
        counterparty: Option<&str>,
        amount: i64,
        due: impl Into<Option<&str>>,
    ) {
        let due = due.into();
        let typed = json!({"label": label, "counterparty": counterparty, "expectedAmount": amount, "cadence": "MONTHLY", "nextDueDate": due});
        let r = self.client.post("/api/recurring").json(&typed).send().await;
        assert_eq!(r.status, 201, "{}", r.text());
    }

    /// What the next 30 days count, by label.
    async fn dues(&self) -> Vec<(String, String)> {
        let calendar = self.get("/api/recurring/calendar?horizonDays=30").await;
        let mut dues: Vec<_> = calendar
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                let label = o["label"].as_str().unwrap().to_owned();
                (label, num(&o["expectedAmount"]))
            })
            .collect();
        dues.sort();
        dues
    }
}

fn due(label: &str, amount: &str) -> (String, String) {
    (label.to_owned(), amount.to_owned())
}

/// A first import is detected before its transfers are categorised, so the other leg is enough; an
/// account outside Picsou has none, so the category is.
#[tokio::test]
async fn a_transfer_between_own_accounts_is_not_joined_into_an_income() {
    let dates = ["2025-11-02", "2025-12-02", "2026-01-02"];
    for (sent, received) in [(Some(false), false), (Some(true), false), (None, true)] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let savings = c.account("Savings", AccountType::Savings).await;
        let own = c.category("Own accounts", "TRANSFER", None).await;
        if sent.is_some() {
            c.changing(&checking, "-300", "JANE EXAMPLE", &dates).await;
        }
        c.changing(&savings, "300", "JANE EXAMPLE", &dates).await;
        for (account, filed) in [(&checking, sent == Some(true)), (&savings, received)] {
            if filed {
                picsou::db::query(
                    "UPDATE \"transaction\" SET category_id = $1 WHERE account_id = $2",
                )
                .bind(own)
                .bind(account.id)
                .execute(&c.app.state.db)
                .await
                .unwrap();
            }
        }
        assert_eq!(c.detected().await, [], "{sent:?} {received}");
    }
}

/// The account the money used to leave is gone, so only the last transfers show their other leg.
#[tokio::test]
async fn a_transfer_older_than_the_other_account_is_not_an_income() {
    let c = ctx().await;
    let checking = c.account("New bank", AccountType::Checking).await;
    let savings = c.account("Savings", AccountType::Savings).await;
    let dates = [
        "2025-08-02",
        "2025-09-02",
        "2025-10-02",
        "2025-11-02",
        "2025-12-02",
        "2026-01-02",
    ];
    c.changing(&savings, "300", "JANE EXAMPLE", &dates).await;
    c.changing(&checking, "-300", "JANE EXAMPLE", &dates[4..])
        .await;
    assert_eq!(c.detected().await, []);
}

/// Neither the loan's side of a repayment nor a transfer of the same amount makes a bill a transfer.
#[tokio::test]
async fn a_bill_is_not_a_transfer_because_of_an_equal_amount_elsewhere() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let loan = c.account("Loan", AccountType::Loan).await;
    let savings = c.account("Savings", AccountType::Savings).await;
    let own = c.category("Own accounts", "TRANSFER", None).await;
    let dates = ["2025-11-02", "2025-12-02", "2026-01-02"];
    c.changing(&checking, "-900", "EXAMPLE LENDER", &dates)
        .await;
    c.changing(&checking, "-50", "EXAMPLE POWER", &dates).await;
    for (i, date) in dates.into_iter().enumerate() {
        c.tx(&loan, date, "900", &format!("Repayment {i}"), None)
            .await;
        c.tx(&savings, date, "50", &format!("Saved {i}"), Some(own))
            .await;
    }
    let labels: Vec<String> = c.detected().await.into_iter().map(|s| s.1).collect();
    assert!(labels.contains(&"Example Lender".to_owned()), "{labels:?}");
    assert!(labels.contains(&"Example Power".to_owned()), "{labels:?}");
}

/// The typed series counts until the member chooses; one that differs, or ended, holds nothing back.
#[tokio::test]
async fn a_payment_that_looks_like_a_typed_series_is_only_suggested() {
    for (counterparty, amount, next, status) in [
        (None, 2000, Some("2025-11-28"), "SUGGESTED"),
        (None, 2000, None, "SUGGESTED"),
        (Some("Acmé"), 2000, Some("2026-01-27"), "SUGGESTED"),
        (
            Some("Other Employer"),
            2000,
            Some("2026-01-27"),
            "CONFIRMED",
        ),
        (None, 300, Some("2026-01-27"), "CONFIRMED"),
        (None, -2000, Some("2026-01-27"), "CONFIRMED"),
        (None, 2000, Some("2026-01-10"), "CONFIRMED"),
        (None, 2000, Some("2024-06-27"), "CONFIRMED"),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        c.typed("Salaire", counterparty, amount, next).await;
        let dates = ["2025-10-27", "2025-11-27", "2025-12-27"];
        c.changing(&checking, "2010", "ACME PAYROLL", &dates).await;
        for _ in 0..2 {
            let series = c.detected().await;
            let found: Vec<_> = series
                .iter()
                .map(|s| (s.1.as_str(), s.2.as_str()))
                .collect();
            assert_eq!(
                found,
                [("Salaire", "CONFIRMED"), ("Acme Payroll", status)],
                "{counterparty:?} {amount} {next:?}"
            );
        }
        let counted = c.dues().await.iter().any(|d| d.0 == "Acme Payroll");
        assert_eq!(counted, status == "CONFIRMED");
    }
}

#[tokio::test]
async fn series_typed_by_hand_keep_their_amounts_and_hold_back_one_payment_each() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    c.typed("Internet", None, -30, "2026-02-05").await;
    c.typed("Mobile", None, -29, "2026-02-05").await;
    let dates = ["2025-11-05", "2025-12-05", "2026-01-05"];
    c.changing(&checking, "-29", "EXAMPLE MOBILE", &dates).await;
    c.changing(&checking, "-30", "EXAMPLE FIBRE", &dates).await;
    c.detected().await;
    let typed = [due("Internet", "-30.00"), due("Mobile", "-29.00")];
    assert_eq!(c.dues().await, typed);

    c.changing(&checking, "-30", "EXAMPLE GYM", &dates).await;
    c.detected().await;
    let dues = c.dues().await;
    assert_eq!(dues[0], due("Example Gym", "-30.00"));
    assert_eq!(dues[1..], typed);

    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    c.typed("Music", None, -11, "2026-02-05").await;
    c.typed("Streaming", Some("EXAMPLE VIDEO"), -11, "2026-02-05")
        .await;
    c.changing(&checking, "-11", "EXAMPLE VIDEO", &dates).await;
    c.changing(&checking, "-11", "EXAMPLE MUSIC", &dates).await;
    c.detected().await;
    let typed = [due("Music", "-11.00"), due("Streaming", "-11.00")];
    assert_eq!(c.dues().await, typed);
}

/// A salary paid a few days early before a holiday is still the one the member typed, whether they
/// typed its usual day before or the last one after.
#[tokio::test]
async fn one_early_payment_does_not_count_a_typed_salary_twice() {
    let usual = ["2025-09-27", "2025-10-27", "2025-11-27"];
    for typed_first in [true, false] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        if typed_first {
            c.typed("Salaire", None, 2000, "2026-01-27").await;
        }
        c.changing(&checking, "2000", "ACME PAYROLL", &usual).await;
        if typed_first {
            c.detected().await;
        }
        c.described(
            &checking,
            "2000",
            &[("2025-12-23", "VIR SEPA ACME PAYROLL Réf CD004")],
        )
        .await;
        if !typed_first {
            c.typed("Salaire", None, 2000, "2026-01-23").await;
        }
        c.detected().await;
        assert_eq!(c.dues().await, [due("Salaire", "2000.00")], "{typed_first}");
    }
}

/// "Internet" is the fibre, typed because its reference changes: it was never detected. The member may
/// have ignored the suggestion for that reason. The gym is another bill, even closer in price.
#[tokio::test]
async fn a_typed_series_holds_back_the_payment_it_was_typed_for() {
    let dates = ["2025-11-05", "2025-12-05", "2026-01-05"];
    for (fibre, detected_first, ignored) in [
        ("-30", false, false),
        ("-29.99", true, false),
        ("-29.99", true, true),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        c.typed("Internet", None, -30, "2026-02-05").await;
        c.changing(&checking, fibre, "EXAMPLE FIBRE", &dates).await;
        if detected_first {
            let (id, label, status) = c.detected().await.pop().unwrap();
            assert_eq!((&*label, &*status), ("Example Fibre", "SUGGESTED"));
            if ignored {
                let r = c.client.post(&format!("/api/recurring/{id}/ignore"));
                assert_eq!(r.send().await.status, 200);
            }
        }
        for date in dates {
            c.tx(&checking, date, "-30", "EXAMPLE GYM", None).await;
        }
        c.detected().await;
        let both = [due("EXAMPLE GYM", "-30.00"), due("Internet", "-30.00")];
        assert_eq!(c.dues().await, both, "{fibre} {detected_first} {ignored}");
    }
}

/// The video was ignored before "Music" was typed, so "Music" was never about it.
#[tokio::test]
async fn a_payment_ignored_before_a_series_was_typed_does_not_take_it() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let dates = ["2025-11-05", "2025-12-05", "2026-01-05"];
    for date in dates {
        c.tx(&checking, date, "-10", "EXAMPLE VIDEO", None).await;
    }
    let (id, ..) = c.detected().await.pop().unwrap();
    let r = c.client.post(&format!("/api/recurring/{id}/ignore"));
    assert_eq!(r.send().await.status, 200);

    c.typed("Music", None, -10, "2026-02-05").await;
    c.changing(&checking, "-10", "EXAMPLE TUNES", &dates).await;
    c.detected().await;
    assert_eq!(c.dues().await, [due("Music", "-10.00")]);
}

/// Paid to someone until 2024, received from them since.
#[tokio::test]
async fn a_series_that_ended_leaves_its_label_to_the_other_direction() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    for date in ["2024-08-15", "2024-09-15", "2024-10-15"] {
        c.tx(&checking, date, "-50", "JANE EXAMPLE", None).await;
    }
    let found = picsou::budget::detection::detect(&c.app.state, c.member, day("2024-11-01")).await;
    assert_eq!(found.unwrap(), 1);
    for date in ["2025-11-10", "2025-12-10", "2026-01-10"] {
        c.tx(&checking, date, "50", "JANE EXAMPLE", None).await;
    }
    c.detected().await;
    assert_eq!(c.dues().await, [due("JANE EXAMPLE", "50.00")]);
}

/// Three equal payments confirm themselves, whatever the first one was under an older reference.
#[tokio::test]
async fn a_smaller_first_payment_does_not_delay_a_fixed_contract() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let first = "PRLV SEPA EXAMPLE POWER RUM A100";
    c.described(&checking, "-24", &[("2025-10-05", first)])
        .await;
    let text = "PRLV SEPA EXAMPLE POWER RUM B200";
    let rows = ["2025-11-05", "2025-12-05", "2026-01-05"].map(|date| (date, text));
    c.described(&checking, "-30", &rows).await;
    c.detected().await;
    let expected = [due("Example Power Rum B200", "-30.00")];
    assert_eq!(c.dues().await, expected);
}

/// The form opens on "expense": the same name and a near amount say it is a salary, another amount
/// does not.
#[tokio::test]
async fn a_typed_sign_is_put_right_only_by_payments_of_a_near_amount() {
    for (received, expected) in [
        ("2000", "2000.00"),
        ("2150", "2150.00"),
        ("500", "-2000.00"),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        c.typed("Acme Payroll", None, -2000, "2026-01-27").await;
        let dates = ["2025-10-27", "2025-11-27", "2025-12-27"];
        c.changing(&checking, received, "ACME PAYROLL", &dates)
            .await;
        c.detected().await;
        assert_eq!(c.dues().await, [due("Acme Payroll", expected)]);
    }

    // The due date of a typed series never moves, so an old one has not ended for all that.
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    c.typed("Jane Example", None, -200, "2025-10-05").await;
    let dates = ["2025-11-05", "2025-12-05", "2026-01-05"];
    c.changing(&checking, "500", "JANE EXAMPLE", &dates).await;
    c.detected().await;
    let series = c.get("/api/recurring").await;
    assert_eq!(num(&series[0]["expectedAmount"]), "-200.00", "{series}");
}

/// Two connections to one bank import the same salary under two labels; one copy leaves the budget.
#[tokio::test]
async fn a_series_seen_only_in_an_uncounted_copy_leaves_the_recurring_totals() {
    let c = ctx().await;
    let copy = c.account("Copy", AccountType::Checking).await;
    let kept = c.account("Kept", AccountType::Checking).await;
    for date in ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"] {
        c.tx(&copy, date, "3000", "ACME", None).await;
        c.tx(&copy, date, "-30", "GYM", None).await;
        c.tx(&kept, date, "3000", "ACME SALARY", None).await;
    }
    let manual = c
        .client
        .post("/api/recurring")
        .json(&json!({"label": "Rent", "expectedAmount": -700, "cadence": "MONTHLY", "nextDueDate": "2026-02-01"}))
        .send()
        .await;
    assert_eq!(manual.status, 201, "{}", manual.text());
    let rent = manual.json()["id"].as_i64().unwrap();
    let r = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(r, json!({"detected": 3}));

    let labels = async |path: &str| -> Vec<String> {
        let mut labels: Vec<String> = c
            .get(path)
            .await
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["label"].as_str().unwrap().to_owned())
            .collect();
        labels.sort();
        labels
    };
    let set = async |sql: &str| {
        picsou::db::query(sql)
            .bind(copy.id)
            .execute(&c.app.state.db)
            .await
            .unwrap();
    };

    for (out, back) in [
        (
            "UPDATE account SET hidden = true WHERE id = $1",
            "UPDATE account SET hidden = false WHERE id = $1",
        ),
        (
            "UPDATE account SET deleted_at = '2026-01-10 00:00:00' WHERE id = $1",
            "UPDATE account SET deleted_at = NULL WHERE id = $1",
        ),
        (
            "UPDATE \"transaction\" SET budget_neutral = true WHERE account_id = $1",
            "UPDATE \"transaction\" SET budget_neutral = false WHERE account_id = $1",
        ),
    ] {
        set(out).await;
        for path in ["/api/recurring", "/api/recurring/calendar?horizonDays=30"] {
            assert_eq!(
                labels(path).await,
                ["ACME SALARY", "Rent"],
                "{path} after {out}"
            );
        }
        assert_eq!(labels("/api/recurring/activity").await, ["ACME SALARY"]);
        set(back).await;
        assert_eq!(
            labels("/api/recurring").await,
            ["ACME", "ACME SALARY", "GYM", "Rent"],
            "{back}"
        );
    }

    // The label of a series left out is free again, even ignored, for a new series and for a renamed one.
    set(
        "UPDATE recurring_series SET status = 'IGNORED' WHERE id IN \
         (SELECT recurring_series_id FROM \"transaction\" WHERE account_id = $1)",
    )
    .await;
    set("UPDATE account SET hidden = true WHERE id = $1").await;
    let typed = |label: &str| json!({"label": label, "expectedAmount": 10, "cadence": "MONTHLY", "nextDueDate": "2026-02-01"});
    let added = c.client.post("/api/recurring").json(&typed("Acme"));
    assert_eq!(added.send().await.status, 201);
    let renamed = c
        .client
        .put(&format!("/api/recurring/{rent}"))
        .json(&typed("Gym"));
    assert_eq!(renamed.send().await.status, 200);
    assert_eq!(
        labels("/api/recurring").await,
        ["ACME SALARY", "Acme", "Gym"]
    );
}

impl Ctx {
    async fn detect(&self) -> Value {
        let r = self.client.post("/api/recurring/detect").send().await;
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    }

    async fn assert_recurring(&self, expected: &[&str]) {
        for path in ["/api/recurring", "/api/recurring/calendar?horizonDays=30"] {
            let list = self.get(path).await;
            let mut labels: Vec<&str> = list
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["label"].as_str().unwrap())
                .collect();
            labels.sort_unstable();
            assert_eq!(labels, expected, "{path}");
        }
    }

    async fn hide(&self, account: &Account) {
        let path = format!("/api/accounts/{}/visibility", account.id);
        let r = self.client.put(&path).json(&json!({"hidden": true}));
        assert_eq!(r.send().await.status, 200);
    }

    /// Two connections import the same payments under the same labels; returns the older copy.
    async fn same_label_copies(&self) -> Account {
        let dates = ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"];
        let old = self.account("Old link", AccountType::Checking).await;
        let new = self.account("New link", AccountType::Checking).await;
        for copy in [&old, &new] {
            for date in dates {
                self.tx(copy, date, "3000", "ACME", None).await;
                self.tx(copy, date, "-30", "GYM", None).await;
            }
            if copy.id == old.id {
                assert_eq!(self.detect().await, json!({"detected": 2}));
            }
        }
        old
    }
}

#[tokio::test]
async fn hiding_or_deleting_the_older_copy_keeps_what_the_visible_copy_still_pays() {
    for detected_since in [true, false] {
        for deleted in [true, false] {
            let c = ctx().await;
            let old = c.same_label_copies().await;
            if detected_since {
                assert_eq!(c.detect().await, json!({"detected": 0}));
            }
            if deleted {
                let r = c.client.delete(&format!("/api/accounts/{}", old.id));
                assert_eq!(r.send().await.status, 204);
            } else {
                c.hide(&old).await;
            }
            c.assert_recurring(&["ACME", "GYM"]).await;
        }
    }
}

/// While both copies are visible no series can be found; the one left forms it on its own.
#[tokio::test]
async fn hiding_or_deleting_a_copy_before_any_detection_finds_the_series_of_the_other() {
    for deleted in [true, false] {
        let c = ctx().await;
        let old = c.account("Old link", AccountType::Checking).await;
        let new = c.account("New link", AccountType::Checking).await;
        for date in ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"] {
            for copy in [&old, &new] {
                c.tx(copy, date, "-30", "GYM", None).await;
            }
        }
        assert_eq!(c.detect().await, json!({"detected": 0}));
        if deleted {
            let r = c.client.delete(&format!("/api/accounts/{}", old.id));
            assert_eq!(r.send().await.status, 204);
        } else {
            c.hide(&old).await;
        }
        c.assert_recurring(&["GYM"]).await;
    }
}

/// The newer copy holds too few payments to form the series again on its own.
#[tokio::test]
async fn a_quarterly_payment_survives_hiding_the_older_copy() {
    for detected_since in [true, false] {
        let c = ctx().await;
        let old = c.account("Old link", AccountType::Checking).await;
        for date in ["2025-04-20", "2025-07-20", "2025-10-20"] {
            c.tx(&old, date, "-90", "WATER", None).await;
        }
        assert_eq!(c.detect().await, json!({"detected": 1}));
        let new = c.account("New link", AccountType::Checking).await;
        c.tx(&new, "2025-10-22", "-90", "WATER", None).await;
        // Other payments under that name are no copies: another amount, another day.
        let other = c.account("Other", AccountType::Checking).await;
        c.tx(&other, "2025-10-20", "-15", "WATER", None).await;
        c.tx(&other, "2025-11-20", "-90", "WATER", None).await;
        if detected_since {
            assert_eq!(c.detect().await, json!({"detected": 0}));
        }
        c.hide(&old).await;
        c.assert_recurring(&["WATER"]).await;
        c.hide(&new).await;
        c.assert_recurring(&[]).await;
    }
}

/// Each payment has its own reference, so its copy is found by the payee.
#[tokio::test]
async fn a_payment_whose_reference_changes_survives_hiding_or_deleting_the_older_copy() {
    for deleted in [false, true] {
        let c = ctx().await;
        let old = c.account("Old link", AccountType::Checking).await;
        let dates = ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"];
        c.changing(&old, "3000", "ACME", &dates).await;
        assert_eq!(c.detect().await, json!({"detected": 1}));
        let new = c.account("New link", AccountType::Checking).await;
        c.changing(&new, "3000", "ACME", &["2025-12-06", "2026-01-05"])
            .await;
        // Same amount and day, but another payee.
        c.changing(&new, "3000", "OTHER", &["2026-01-05"]).await;
        if deleted {
            let r = c.client.delete(&format!("/api/accounts/{}", old.id));
            assert_eq!(r.send().await.status, 204);
        } else {
            c.hide(&old).await;
        }
        c.assert_recurring(&["Acme"]).await;
        let series = c.get("/api/recurring").await[0]["id"].as_i64().unwrap();
        assert_eq!(c.linked(series, "ACME").await, 6);
        assert_eq!(c.linked(series, "OTHER").await, 0);
    }
}

/// Two contracts with one payee, at the same price and on the same day: the reference tells whose
/// copy is whose, and a third one is nobody's.
#[tokio::test]
async fn copies_of_two_contracts_with_one_payee_keep_to_their_own_series() {
    let c = ctx().await;
    let old = c.account("Old link", AccountType::Checking).await;
    let new = c.account("New link", AccountType::Checking).await;
    let lines = [
        "PRLV SEPA TELECOM RUM AB1001",
        "PRLV SEPA TELECOM RUM AB2002",
    ];
    for line in lines {
        let rows = ["2025-10-05", "2025-11-05", "2025-12-05"].map(|date| (date, line));
        c.described(&old, "-20", &rows).await;
    }
    assert_eq!(c.detect().await, json!({"detected": 2}));
    for line in lines {
        c.described(&new, "-20", &[("2025-12-05", line)]).await;
    }
    c.described(
        &new,
        "-20",
        &[("2025-12-05", "PRLV SEPA TELECOM RUM AB3003")],
    )
    .await;
    c.hide(&old).await;
    let series = c.get("/api/recurring").await;
    let ids: Vec<i64> = series
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    for id in ids {
        let first = c.linked(id, "AB1001").await;
        let second = c.linked(id, "AB2002").await;
        assert_eq!(c.linked(id, "AB3003").await, 0);
        assert_eq!((first.min(second), first.max(second)), (0, 4));
    }
}

#[tokio::test]
async fn recurring_label_matching_is_unicode_case_insensitive() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;

    // Create a confirmed series with an uppercase accented initial.
    let created = c
        .client
        .post("/api/recurring")
        .json(&json!({"label": "Élodie", "expectedAmount": -25.00, "cadence": "MONTHLY", "nextDueDate": "2026-02-05"}))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    let series_id = created.json()["id"].as_i64().unwrap();

    // Direct lookup with lowercase accented equivalent must find the exact same row on both PG and SQLite.
    let by_label = picsou::budget::recurring::lock_by_label(&c.app.state.db, c.member)
        .await
        .unwrap();
    let found = by_label.get(&picsou::budget::recurring::label_key("élodie"));
    assert_eq!(found.map(|s| s.id), Some(series_id));

    // Detection on transactions with lowercase accented label updates the existing series instead of duplicating it.
    for date in ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"] {
        c.tx(&checking, date, "-25.00", "élodie", None).await;
    }
    let detected = c.client.post("/api/recurring/detect").send().await.json();
    assert_eq!(detected, json!({"detected": 1}));

    let list = c.get("/api/recurring").await;
    let rows = list.as_array().unwrap();
    assert_eq!(
        rows.len(),
        1,
        "expected existing accented series to be reused, got: {rows:?}"
    );
    assert_eq!(rows[0]["id"], series_id);
}

#[tokio::test]
async fn ai_job_needs_no_member_switch_and_abstains_until_a_provider_is_plugged() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let tx = c
        .tx(&checking, "2026-01-02", "-12", "Mystery shop", None)
        .await;
    let idle = c.get("/api/transactions/categorize-ai/status").await;
    assert_eq!(
        idle,
        json!({"running": false, "total": 0, "processed": 0, "applied": 0, "suggested": 0, "done": false})
    );
    let r = c
        .client
        .post("/api/transactions/categorize-ai")
        .send()
        .await;
    // No switch to turn on: the request is the opt-in. Without a provider every call abstains.
    assert_eq!(r.status, 202);
    assert_eq!(r.json()["total"], 1);
    let mut first = Value::Null;
    for _ in 0..100 {
        first = c.get("/api/transactions/categorize-ai/status").await;
        if first["done"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        (
            first["done"].clone(),
            first["applied"].clone(),
            first["suggested"].clone()
        ),
        (json!(true), json!(0), json!(0))
    );
    assert_eq!(c.get("/api/budget/settings").await["aiAvailable"], false);

    struct Fixed;
    #[async_trait::async_trait]
    impl AiCategorizer for Fixed {
        async fn max_concurrency(&self) -> usize {
            2
        }
        async fn provider(&self) -> (String, Option<String>) {
            ("test".into(), Some("m".into()))
        }
        async fn categorize(
            &self,
            _: &CategorizationInput,
            _: &[CategoryOption],
            _: &[Example],
        ) -> CategorizationResult {
            CategorizationResult {
                suggestion: Some(CategorySuggestion {
                    category_slug: "courses".into(),
                    confidence: d("0.5"),
                }),
                ..CategorizationResult::empty("OK")
            }
        }
    }
    c.app.state.budget.ai.set(Arc::new(Fixed));
    assert_eq!(c.get("/api/budget/settings").await["aiAvailable"], true);
    c.client.put("/api/budget/settings").json(&json!({"cycleStartDay": 1, "aiMode": "AUTO_HIGH_CONFIDENCE", "aiConfidenceThreshold": 80})).send().await;
    let r = c
        .client
        .post("/api/transactions/categorize-ai")
        .send()
        .await
        .json();
    assert_eq!(
        (r["running"].clone(), r["total"].clone()),
        (json!(true), json!(1))
    );
    let mut status = Value::Null;
    for _ in 0..100 {
        status = c.get("/api/transactions/categorize-ai/status").await;
        if status["done"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        (
            status["processed"].clone(),
            status["suggested"].clone(),
            status["applied"].clone()
        ),
        (json!(1), json!(1), json!(0))
    );
    let confidence: Option<i32> =
        picsou::db::query_scalar("SELECT ai_confidence FROM \"transaction\" WHERE id = $1")
            .bind(tx)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(confidence, Some(50));
    let logs: i64 =
        picsou::db::query_scalar("SELECT COUNT(*) FROM ai_call_log WHERE provider = 'test'")
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(logs, 1);
}

#[tokio::test]
async fn logo_proxy_is_opt_in_cached_and_falls_back_to_404() {
    let c = ctx().await;
    let brand: (i64, String) = picsou::db::query_as("SELECT id, logo_domain FROM merchant_brand WHERE logo_domain IS NOT NULL ORDER BY id LIMIT 1")
        .fetch_one(&c.app.state.db).await.unwrap();
    let r = c
        .client
        .get(&format!("/api/merchants/{}/logo", brand.0))
        .send()
        .await;
    assert_eq!((r.status.as_u16(), r.body.len()), (404, 0));

    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::path(format!("/ip3/{}.ico", brand.1)))
        .respond_with(
            wiremock::ResponseTemplate::new(200).set_body_raw(vec![1u8, 2, 3], "image/x-icon"),
        )
        .expect(1)
        .mount(&server)
        .await;
    c.app
        .state
        .budget
        .logos
        .set(Arc::new(DuckDuckGo::new(&server.uri())));
    c.client
        .put("/api/budget/settings")
        .json(&json!({"cycleStartDay": 1, "logoFetchEnabled": true, "aiMode": "SUGGEST"}))
        .send()
        .await;
    for _ in 0..2 {
        let r = c
            .client
            .get(&format!("/api/merchants/{}/logo", brand.0))
            .send()
            .await;
        assert_eq!(r.status, 200);
        assert_eq!(r.header("content-type"), Some("image/x-icon"));
        assert_eq!(r.header("cache-control"), Some("max-age=86400, private"));
        assert_eq!(r.body, vec![1u8, 2, 3]);
    }
    assert_eq!(
        c.client
            .get("/api/merchants/999999/logo")
            .send()
            .await
            .status,
        404
    );
}

#[tokio::test]
async fn refs_handles_soft_deleted_account_without_panicking() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    c.tx(&checking, "2026-01-05", "-15", "Coffee", None).await;
    let rows = picsou::budget::repo::member_between(
        &c.app.state.db,
        c.member,
        day("2026-01-01"),
        day("2026-01-31"),
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 1);
    picsou::db::query("UPDATE account SET deleted_at = $2 WHERE id = $1")
        .bind(checking.id)
        .bind(c.app.state.clock.now())
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let refs = picsou::budget::repo::Refs::load(&c.app.state.db, &rows)
        .await
        .unwrap();
    assert!(refs.account(&rows[0]).is_none());
    assert!(refs.response(&rows[0]).is_none());
}

#[tokio::test]
async fn logo_fetch_aborts_streaming_body_past_size_cap() {
    use picsou::budget::logos::LogoSource;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req = [0u8; 2048];
        let _ = socket.read(&mut req).await;
        let _ = socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: image/png\r\n\r\n",
            )
            .await;
        let payload = vec![0xABu8; 64 * 1024];
        let header = format!("{:x}\r\n", payload.len());
        // Send 1152 KiB (> 1 MiB cap) and hold the stream open without a terminating 0 chunk.
        for _ in 0..18 {
            if socket.write_all(header.as_bytes()).await.is_err()
                || socket.write_all(&payload).await.is_err()
                || socket.write_all(b"\r\n").await.is_err()
            {
                return;
            }
        }
        let _ = socket.flush().await;
        tokio::time::sleep(Duration::from_secs(30)).await;
    });

    let ddg = DuckDuckGo::new(&format!("http://{addr}"));
    let result = tokio::time::timeout(Duration::from_secs(2), ddg.fetch("example.com"))
        .await
        .expect("logo fetch must abort once the 1 MiB cap is exceeded instead of waiting for EOF");
    assert!(result.is_none());
    server.abort();
}

#[tokio::test]
async fn ai_job_does_not_copy_failed_leader_error_to_same_chunk_duplicates() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let tx1 = c
        .tx(&checking, "2026-01-02", "-8.50", "Boulangerie Martin", None)
        .await;
    let tx2 = c
        .tx(
            &checking,
            "2026-01-03",
            "-11.00",
            "Boulangerie Martin",
            None,
        )
        .await;

    struct FailFirst {
        calls: AtomicUsize,
    }
    #[async_trait::async_trait]
    impl AiCategorizer for FailFirst {
        async fn max_concurrency(&self) -> usize {
            4
        }
        async fn provider(&self) -> (String, Option<String>) {
            ("flaky".into(), Some("m".into()))
        }
        async fn categorize(
            &self,
            _: &CategorizationInput,
            _: &[CategoryOption],
            _: &[Example],
        ) -> CategorizationResult {
            if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
                CategorizationResult {
                    error: Some("temporary provider error".into()),
                    ..CategorizationResult::empty("ERROR")
                }
            } else {
                CategorizationResult {
                    suggestion: Some(CategorySuggestion {
                        category_slug: "courses".into(),
                        confidence: d("0.95"),
                    }),
                    ..CategorizationResult::empty("OK")
                }
            }
        }
    }

    c.app.state.budget.ai.set(Arc::new(FailFirst {
        calls: AtomicUsize::new(0),
    }));
    c.client
        .put("/api/budget/settings")
        .json(&json!({
            "cycleStartDay": 1,
            "aiCategorizationEnabled": true,
            "aiMode": "AUTO_HIGH_CONFIDENCE",
            "aiConfidenceThreshold": 80
        }))
        .send()
        .await;

    let started = c
        .client
        .post("/api/transactions/categorize-ai")
        .send()
        .await
        .json();
    assert_eq!(started["total"], 2);

    let mut status = Value::Null;
    for _ in 0..100 {
        status = c.get("/api/transactions/categorize-ai/status").await;
        if status["done"] == true {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(status["processed"], 2);
    assert_eq!(
        status["applied"], 1,
        "same-chunk duplicate must not inherit the leader's ERROR: {status}"
    );

    let logs: Vec<(i64, String, Option<String>, bool)> = picsou::db::query_as(
        "SELECT transaction_id, status, error, applied FROM ai_call_log \
         WHERE provider = 'flaky' ORDER BY id",
    )
    .fetch_all(&c.app.state.db)
    .await
    .unwrap();
    assert_eq!(logs.len(), 2, "{logs:?}");
    assert_eq!(logs[0].0, tx2);
    assert_eq!(logs[0].1, "ERROR");
    assert_eq!(logs[1].0, tx1);
    assert_eq!(logs[1].1, "OK");
    assert!(logs[1].2.is_none());
    assert!(logs[1].3);
}

#[tokio::test]
async fn envelopes_list_batches_multiple_rollups_leaves_and_empty_budgets() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let snacks = c.category("Snacks", "EXPENSE", Some(food)).await;
    let transport = c.category("Transport", "EXPENSE", None).await;
    let unused = c.category("Unused", "EXPENSE", None).await;

    for (cat, limit) in [(food, 400.0), (transport, 100.0), (unused, 50.0)] {
        let r = c
            .client
            .post("/api/budgets")
            .json(&json!({"categoryId": cat, "monthlyLimit": limit}))
            .send()
            .await;
        assert_eq!(r.status, 201);
    }

    c.tx(&checking, "2026-01-05", "-120.50", "Market", Some(food))
        .await;
    c.tx(&checking, "2026-01-06", "-30.00", "Chips", Some(snacks))
        .await;
    c.tx(&checking, "2026-01-07", "-25.00", "Metro", Some(transport))
        .await;

    let list = c.get("/api/budgets").await;
    let arr = list.as_array().unwrap();
    assert_eq!(arr.len(), 3);
    assert_eq!(
        (
            arr[0]["categoryId"].as_i64(),
            arr[0]["rollup"].as_bool(),
            num(&arr[0]["spent"])
        ),
        (Some(food), Some(true), "150.50000000".into())
    );
    assert_eq!(
        (
            arr[1]["categoryId"].as_i64(),
            arr[1]["rollup"].as_bool(),
            num(&arr[1]["spent"])
        ),
        (Some(transport), Some(false), "25.00000000".into())
    );
    assert_eq!(
        (
            arr[2]["categoryId"].as_i64(),
            arr[2]["rollup"].as_bool(),
            num(&arr[2]["spent"])
        ),
        (Some(unused), Some(false), "0".into())
    );
}

#[tokio::test]
async fn envelopes_and_cashflow_convert_foreign_currency_transactions_to_euros() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let yahoo = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v8/finance/chart/USDEUR=X"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "chart": {"result": [{
                "meta": {"currency": "EUR", "regularMarketPrice": 0.9},
                "timestamp": [1768471200],
                "indicators": {"quote": [{"close": [0.9]}]}
            }], "error": null}
        })))
        .mount(&yahoo)
        .await;
    let app = TestApp::builder()
        .with_admin()
        .env("YAHOO_FINANCE_BASE_URL", yahoo.uri())
        .spawn()
        .await;
    let (_, member) = app.create_member("alice", "password-1234").await;
    let client = app.login("alice", "password-1234").await;
    let c = Ctx {
        app,
        member,
        client,
    };

    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let r = c
        .client
        .post("/api/budgets")
        .json(&json!({"categoryId": food, "monthlyLimit": 400.0}))
        .send()
        .await;
    assert_eq!(r.status, 201, "{}", r.text());

    c.tx(&checking, "2026-01-05", "-100", "Shop", Some(food))
        .await;
    let mut usd = NewTransaction::new(checking.id, day("2026-01-06"), "Diner", d("-100"));
    usd.counterparty = Some("Diner".to_owned());
    usd.category_id = Some(food);
    usd.native_currency = "USD".to_owned();
    transactions::insert(&c.app.state.db, &usd, epoch())
        .await
        .unwrap();

    // 100 EUR + 100 USD at 0.90 = 190 EUR, not 200.
    let b = &c.get("/api/budgets").await[0];
    assert_eq!(d(&num(&b["spent"])), d("190"));

    // Two USD 0.04 charges each round to EUR 0.04. A combined conversion would lose a cent.
    usd.amount = d("-0.04");
    for _ in 0..2 {
        transactions::insert(&c.app.state.db, &usd, epoch())
            .await
            .unwrap();
    }
    for path in ["/api/cashflow", "/api/cashflow/flow"] {
        assert_eq!(
            d(&num(&c.get(path).await["expense"])),
            d("190.08"),
            "{path}"
        );
    }
    let spending = c.get("/api/spending/by-category").await;
    assert_eq!(d(&num(&spending["totalExpense"])), d("190.08"));
}

#[tokio::test]
async fn concurrent_first_reads_seed_the_default_categories_once() {
    let app = TestApp::with_admin().await;
    let (_, member) = app.create_member("alice", "password-1234").await;
    let db = &app.state.db;
    let (a, b) = tokio::join!(
        picsou::ledger::categorize::ensure_seeded(db, member, epoch()),
        picsou::ledger::categorize::ensure_seeded(db, member, epoch()),
    );
    a.unwrap();
    b.unwrap();
    let (rows, slugs): (i64, i64) = picsou::db::query_as(
        "SELECT COUNT(*), COUNT(DISTINCT slug) FROM category WHERE member_id = $1",
    )
    .bind(member)
    .fetch_one(db)
    .await
    .unwrap();
    assert!(rows > 0);
    assert_eq!(rows, slugs, "each default category exists once");
    // A seeded member is answered without opening a write transaction.
    picsou::ledger::categorize::ensure_seeded(db, member, epoch())
        .await
        .unwrap();
}

#[tokio::test]
async fn forward_fill_reads_only_the_asked_accounts() {
    let c = ctx().await;
    let a = c.account("A", AccountType::Checking).await;
    let b = c.account("B", AccountType::Checking).await;
    for (id, bal) in [(a.id, "10"), (b.id, "20")] {
        picsou::db::query(
            "INSERT INTO balance_snapshot (account_id, date, balance, invested_amount, created_at, source) \
             VALUES ($1, $2, $3, $3, now(), 'DERIVED')",
        )
        .bind(id)
        .bind(day("2026-01-02"))
        .bind(d(bal))
        .execute(&c.app.state.db)
        .await
        .unwrap();
    }
    let from = day("2026-01-01");
    let only_a = picsou::ledger::snapshots::forward_fill_data(&c.app.state.db, from, Some(&[a.id]))
        .await
        .unwrap();
    assert_eq!(only_a.len(), 1);
    assert_eq!(only_a[0].account_id, a.id);
    let none = picsou::ledger::snapshots::forward_fill_data(&c.app.state.db, from, Some(&[]))
        .await
        .unwrap();
    assert!(none.is_empty());
    let all = picsou::ledger::snapshots::forward_fill_data(&c.app.state.db, from, None)
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn trade_republic_trades_flow_as_investments_and_stay_out_of_spending() {
    let c = ctx().await;
    let upload_csv = |path: String, csv: String| {
        let client = c.client.clone();
        async move {
            let body = format!(
                "--XyZ\r\nContent-Disposition: form-data; name=\"file\"; filename=\"export.csv\"\r\nContent-Type: text/csv\r\n\r\n{csv}\r\n--XyZ--\r\n"
            );
            let r = client
                .post(&path)
                .body("multipart/form-data; boundary=XyZ", body)
                .send()
                .await;
            assert_eq!(r.status, 200, "{path}: {}", r.text());
            r.json()
        }
    };

    let accounts = upload_csv(
        "/api/tr/import".to_owned(),
        "TR Cash,CHECKING,1000\nTR PEA,PEA,500\nTR Titres,COMPTE_TITRES,500".to_owned(),
    )
    .await;
    let tr_cash = accounts[0]["id"].as_i64().unwrap();
    let tr_pea = accounts[1]["id"].as_i64().unwrap();
    let tr_cto = accounts[2]["id"].as_i64().unwrap();

    let header = "datetime,date,account_type,category,type,asset_class,name,symbol,shares,price,amount,fee,tax,currency,original_amount,original_currency,fx_rate,description,transaction_id";
    let csv = [
        header,
        "2026-01-02T10:00:00Z,2026-01-02,DEFAULT,CASH,DEPOSIT,,,,,,2000.00,0,0,EUR,,,,Salary,tr-sal",
        "2026-01-03T10:00:00Z,2026-01-03,DEFAULT,CASH,CARD_PAYMENT,,,,,,-200.00,0,0,EUR,,,,Groceries,tr-card",
        "2026-01-05T10:00:00Z,2026-01-05,PEA,TRADING,BUY,ETF,World ETF,CW8,3,100,-300.00,0,0,EUR,,,,,tr-buy",
        "2026-01-06T10:00:00Z,2026-01-06,DEFAULT,TRADING,SELL,STOCK,Acme Corp,ACM,1,100,100.00,0,0,EUR,,,,,tr-sell",
    ]
    .join("\n");
    let imported = upload_csv(
        format!("/api/tr/accounts/{tr_cash}/transactions/import-csv"),
        csv,
    )
    .await;
    assert_eq!(
        imported,
        json!({ "inserted": 6, "skipped": 0, "nonEur": 0 })
    );

    // Cashflow excludes both the BUY cash leg and the SELL cash leg.
    let cf = c.get("/api/cashflow").await;
    assert_eq!(d(&num(&cf["income"])), d("2000"));
    assert_eq!(d(&num(&cf["expense"])), d("200"));
    assert_eq!(d(&num(&cf["net"])), d("1800"));

    // Spending breakdown counts only real expenses, never securities purchases.
    let spending = c.get("/api/spending/by-category").await;
    assert_eq!(d(&num(&spending["totalExpense"])), d("200"));
    assert_eq!(spending["categories"].as_array().unwrap().len(), 1);

    // Sankey flow maps BUY -> SAVINGS on TR PEA, SELL -> WITHDRAWAL on TR Titres, and cancels transfers.
    let flow = c.get("/api/cashflow/flow").await;
    assert_eq!(d(&num(&flow["income"])), d("2000"));
    assert_eq!(d(&num(&flow["expense"])), d("200"));
    assert_eq!(d(&num(&flow["net"])), d("1800"));
    assert_eq!(d(&num(&flow["saved"])), d("300"));
    assert_eq!(d(&num(&flow["withdrawn"])), d("100"));
    assert_eq!(d(&num(&flow["transferredOut"])), d("0"));
    assert_eq!(d(&num(&flow["transferredIn"])), d("0"));

    let nodes = flow["nodes"].as_array().unwrap();
    let pea_node = nodes
        .iter()
        .find(|n| n["key"] == format!("acct:{tr_pea}"))
        .expect("TR PEA savings node");
    assert_eq!(pea_node["type"], "SAVINGS");
    assert_eq!(pea_node["assetClass"], "INVESTMENT");
    let cto_node = nodes
        .iter()
        .find(|n| n["key"] == format!("acct:{tr_cto}"))
        .expect("TR Titres withdrawal node");
    assert_eq!(cto_node["type"], "WITHDRAWAL");
    assert_eq!(cto_node["assetClass"], "INVESTMENT");
    assert!(
        !nodes
            .iter()
            .any(|n| n["type"] == "TRANSFER_OUT" || n["type"] == "TRANSFER_IN"),
        "paired TR trade legs must cancel out in external transfers: {nodes:?}"
    );
    let unspent_link = flow["links"].as_array().unwrap().last().unwrap();
    assert_eq!(d(&num(&unspent_link["value"])), d("1600"));

    // Allocation still records the positive investment contribution on TR PEA.
    let alloc = c.get("/api/allocation").await;
    assert_eq!(d(&num(&alloc["totalContributions"])), d("300"));
    let contribs = alloc["contributions"].as_array().unwrap();
    assert_eq!(contribs.len(), 1);
    assert_eq!(contribs[0]["accountId"], tr_pea);
    assert_eq!(contribs[0]["assetClass"], "INVESTMENT");
    assert_eq!(d(&num(&contribs[0]["amount"])), d("300"));

    // Safety net: if a member manually reclassifies a `_cash` leg as EXPENSE, its mirrored `_inv`
    // leg is consumed so the Sankey neither double-counts it as SAVINGS nor invents TRANSFER_OUT.
    let manual_csv = [
        header,
        "2026-01-10T10:00:00Z,2026-01-10,PEA,TRADING,BUY,ETF,World ETF,CW8,1,150,-150.00,0,0,EUR,,,,,tr-manual",
    ]
    .join("\n");
    let imported_manual = upload_csv(
        format!("/api/tr/accounts/{tr_cash}/transactions/import-csv"),
        manual_csv,
    )
    .await;
    assert_eq!(
        imported_manual,
        json!({ "inserted": 2, "skipped": 0, "nonEur": 0 })
    );
    let custom_expense = c.category("Custom Expense", "EXPENSE", None).await;
    let manual_cash_id: i64 = picsou::db::query_scalar(
        "SELECT id FROM \"transaction\" WHERE external_id = 'tr-manual_cash'",
    )
    .fetch_one(&c.app.state.db)
    .await
    .unwrap();
    let reclass = c
        .client
        .put(&format!("/api/transactions/{manual_cash_id}/category"))
        .json(&json!({ "categoryId": custom_expense }))
        .send()
        .await;
    assert_eq!(reclass.status, 204, "{}", reclass.text());

    let flow_after = c.get("/api/cashflow/flow").await;
    assert_eq!(d(&num(&flow_after["expense"])), d("350"));
    assert_eq!(d(&num(&flow_after["saved"])), d("300"));
    assert_eq!(d(&num(&flow_after["withdrawn"])), d("100"));
    assert_eq!(d(&num(&flow_after["transferredOut"])), d("0"));
    assert_eq!(d(&num(&flow_after["transferredIn"])), d("0"));
    let unspent_after = flow_after["links"].as_array().unwrap().last().unwrap();
    assert_eq!(d(&num(&unspent_after["value"])), d("1450"));
}

/// Alice, with a dollar worth 0.90 EUR. The server answers as long as it is kept.
async fn with_a_dollar_rate() -> (wiremock::MockServer, Ctx) {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let yahoo = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v8/finance/chart/USDEUR=X"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "chart": {"result": [{
                "meta": {"currency": "EUR", "regularMarketPrice": 0.9},
                "timestamp": [1768471200],
                "indicators": {"quote": [{"close": [0.9]}]}
            }], "error": null}
        })))
        .mount(&yahoo)
        .await;
    let app = TestApp::builder()
        .with_admin()
        .env("YAHOO_FINANCE_BASE_URL", yahoo.uri())
        .spawn()
        .await;
    let (_, member) = app.create_member("alice", "password-1234").await;
    let client = app.login("alice", "password-1234").await;
    let c = Ctx {
        app,
        member,
        client,
    };
    (yahoo, c)
}

/// The total is in euros, the row in the currency it names.
#[tokio::test]
async fn a_dollar_purchase_on_the_category_page_keeps_its_amount_and_currency_together() {
    let (_yahoo, c) = with_a_dollar_rate().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let food = c.category("Food", "EXPENSE", None).await;
    let mut diner = NewTransaction::new(checking.id, day("2026-01-06"), "Diner", d("-100"));
    diner.category_id = Some(food);
    diner.native_currency = "USD".to_owned();
    transactions::insert(&c.app.state.db, &diner, epoch())
        .await
        .unwrap();

    let detail = c.get(&format!("/api/spending/category/{food}")).await;
    assert_eq!(d(&num(&detail["total"])), d("-90"), "{detail}");
    let row = &detail["transactions"][0];
    assert_eq!(d(&num(&row["amount"])), d("-100"));
    assert_eq!(row["nativeCurrency"], "USD");
}

/// The calendar adds everything up in euros: a card that will debit 100 dollars weighs 90.
#[tokio::test]
async fn a_dollar_cards_payment_due_weighs_its_euros_in_the_calendar() {
    let (_yahoo, c) = with_a_dollar_rate().await;
    let card = c.account("Dollar card", AccountType::CreditCard).await;
    picsou::db::query(
        "UPDATE account SET currency = 'USD', payment_due_date = '2026-01-25', \
         payment_due_amount = 100 WHERE id = $1",
    )
    .bind(card.id)
    .execute(&c.app.state.db)
    .await
    .unwrap();
    let calendar = c.get("/api/recurring/calendar").await;
    assert_eq!(calendar[0]["seriesId"], -card.id, "{calendar}");
    assert_eq!(d(&num(&calendar[0]["expectedAmount"])), d("-90"));
}

/// Alice pays 2,000 yen a month, 12 EUR at 0.006. No provider gives a rate for the yen yet.
async fn with_a_yen_subscription() -> (wiremock::MockServer, Ctx) {
    let yahoo = wiremock::MockServer::start().await;
    let app = TestApp::builder()
        .with_admin()
        .env("YAHOO_FINANCE_BASE_URL", yahoo.uri())
        .spawn()
        .await;
    let (_, member) = app.create_member("alice", "password-1234").await;
    let client = app.login("alice", "password-1234").await;
    let c = Ctx {
        app,
        member,
        client,
    };
    let checking = c.account("Courant", AccountType::Checking).await;
    for date in ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"] {
        let mut row = NewTransaction::new(checking.id, day(date), "EXAMPLE STREAMING", d("-2000"));
        row.counterparty = Some("EXAMPLE STREAMING".to_owned());
        row.native_currency = "JPY".to_owned();
        transactions::insert(&c.app.state.db, &row, epoch())
            .await
            .unwrap();
    }
    (yahoo, c)
}

/// A series is kept in euros: one stored without a rate would stay at 2,000 EUR a month.
#[tokio::test]
async fn a_subscription_without_a_rate_is_not_stored_as_euros() {
    let (_yahoo, c) = with_a_yen_subscription().await;
    c.detected().await;
    assert_eq!(c.get("/api/recurring").await, json!([]));
}

#[tokio::test]
async fn a_rate_that_comes_back_is_no_price_change() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, ResponseTemplate};

    let (yahoo, c) = with_a_yen_subscription().await;
    c.detected().await;

    Mock::given(method("GET"))
        .and(path("/v8/finance/chart/JPYEUR=X"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "chart": {"result": [{
                "meta": {"currency": "EUR", "regularMarketPrice": 0.006},
                "timestamp": [1768471200],
                "indicators": {"quote": [{"close": [0.006]}]}
            }], "error": null}
        })))
        .mount(&yahoo)
        .await;
    // Past the minute a missing rate is remembered.
    c.app.clock.advance(std::time::Duration::from_secs(120));
    c.detected().await;

    let all = c.get("/api/recurring").await;
    assert_eq!(all.as_array().unwrap().len(), 1, "{all}");
    let series = &all[0];
    assert_eq!(d(&num(&series["expectedAmount"])), d("-12"), "{series}");
    assert_eq!(
        (
            series["previousAmount"].clone(),
            series["priceChangedAt"].clone()
        ),
        (Value::Null, Value::Null),
        "the payee never changed its price: {series}"
    );
}

#[tokio::test]
async fn the_rule_preview_names_the_currency_of_a_foreign_row() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let mut row = NewTransaction::new(checking.id, day("2026-01-06"), "EXAMPLE DINER", d("-2000"));
    row.native_currency = "JPY".to_owned();
    transactions::insert(&c.app.state.db, &row, epoch())
        .await
        .unwrap();
    let preview = c
        .client
        .post("/api/categorization-rules/preview")
        .json(&json!({"matchType": "KEYWORD", "pattern": "diner"}))
        .send()
        .await
        .json();
    let row = &preview["transactions"][0];
    assert_eq!(d(&num(&row["amount"])), d("-2000"), "{preview}");
    assert_eq!(row["nativeCurrency"], "JPY", "{preview}");
}

/// The payee bills in euros up to December, then 2,000 yen on 5 January, seen while the yen had
/// a rate. The rate is missing at the next run: the January payment is still paid.
#[tokio::test]
async fn a_missing_rate_does_not_make_a_paid_series_due_again() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for date in ["2025-10-05", "2025-11-05", "2025-12-05"] {
        c.tx(&checking, date, "-12", "EXAMPLE STREAMING", None)
            .await;
    }
    let id = c.detected().await[0].0;
    let mut row = NewTransaction::new(
        checking.id,
        day("2026-01-05"),
        "EXAMPLE STREAMING",
        d("-2000"),
    );
    row.counterparty = Some("EXAMPLE STREAMING".to_owned());
    row.native_currency = "JPY".to_owned();
    let paid = transactions::insert(&c.app.state.db, &row, epoch())
        .await
        .unwrap()
        .id;
    // What the run that had a rate left.
    picsou::db::query("UPDATE \"transaction\" SET recurring_series_id = $1 WHERE id = $2")
        .bind(id)
        .bind(paid)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    picsou::db::query(
        "UPDATE recurring_series SET last_seen_date = '2026-01-05', next_due_date = '2026-02-05' \
         WHERE id = $1",
    )
    .bind(id)
    .execute(&c.app.state.db)
    .await
    .unwrap();

    c.detected().await;
    let all = c.get("/api/recurring").await;
    assert_eq!(all[0]["nextDueDate"], "2026-02-05", "{all}");
}

impl Ctx {
    /// The one series of the member: its amount, its due date and the price it left, if any.
    async fn only_series(&self) -> (Decimal, Value, Value) {
        let all = self.get("/api/recurring").await;
        assert_eq!(all.as_array().unwrap().len(), 1, "{all}");
        let series = &all[0];
        (
            d(&num(&series["expectedAmount"])),
            series["nextDueDate"].clone(),
            series["previousAmount"].clone(),
        )
    }
}

/// The bank takes back the rent of December: the next one is due again on 5 December. A payment in
/// yens to someone else, which has no rate, has nothing to do with it.
#[tokio::test]
async fn a_payment_without_a_rate_does_not_freeze_the_series_of_another_payee() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let mut last = 0;
    for date in [
        "2025-08-05",
        "2025-09-05",
        "2025-10-05",
        "2025-11-05",
        "2025-12-05",
    ] {
        last = c.tx(&checking, date, "-900", "EXAMPLE RENT", None).await;
    }
    let mut foreign =
        NewTransaction::new(checking.id, day("2025-12-20"), "EXAMPLE SHOP", d("-3000"));
    foreign.native_currency = "JPY".to_owned();
    transactions::insert(&c.app.state.db, &foreign, epoch())
        .await
        .unwrap();
    c.detected().await;
    assert_eq!(c.only_series().await.1, json!("2026-01-05"));

    picsou::db::query("DELETE FROM \"transaction\" WHERE id = $1")
        .bind(last)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    c.detected().await;

    assert_eq!(c.only_series().await.1, json!("2025-12-05"));
}

/// Alice's rent, 900 a month, then the amount she typed for the next one.
async fn with_a_rent_edited_to(expected: i64) -> (Ctx, Account) {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for date in ["2025-08-05", "2025-09-05", "2025-10-05", "2025-11-05"] {
        c.tx(&checking, date, "-900", "EXAMPLE RENT", None).await;
    }
    let id = c.detected().await[0].0;
    c.edit_rent(id, "EXAMPLE RENT", expected, "2025-12-10")
        .await;
    (c, checking)
}

impl Ctx {
    async fn edit_rent(&self, id: i64, label: &str, expected: i64, due: &str) {
        let edited = self
            .client
            .put(&format!("/api/recurring/{id}"))
            .json(&json!({
                "label": label,
                "counterparty": "EXAMPLE RENT",
                "expectedAmount": expected,
                "cadence": "MONTHLY",
                "nextDueDate": due,
            }))
            .send()
            .await;
        assert_eq!(edited.status, 200, "{}", edited.text());
    }
}

/// Every sync runs the detection, whether or not it brought a payment.
#[tokio::test]
async fn an_edited_series_keeps_its_figures_until_a_payment_says_otherwise() {
    let (c, checking) = with_a_rent_edited_to(-950).await;
    c.detected().await;
    assert_eq!(
        c.only_series().await,
        (d("-950"), json!("2025-12-10"), Value::Null)
    );

    // The new price is paid once: the usual amount is still the old one.
    c.tx(&checking, "2025-12-10", "-950", "EXAMPLE RENT", None)
        .await;
    c.detected().await;
    assert_eq!(
        c.only_series().await,
        (d("-950"), json!("2026-01-10"), Value::Null)
    );
}

/// The payee never asked for what the member typed, so no price step is told either way.
#[tokio::test]
async fn a_typed_price_stands_only_when_it_is_paid() {
    // 930 is a rise below what counts as a price step.
    for (typed, paid, expected) in [
        (-930, &["-930"][..], "-930"),
        (-930, &["-930", "-930"], "-930"),
        (-950, &["-900"], "-900"),
        (-930, &["-900"], "-900"),
    ] {
        let (c, checking) = with_a_rent_edited_to(typed).await;
        for (date, amount) in ["2025-12-10", "2026-01-10"].into_iter().zip(paid) {
            c.tx(&checking, date, amount, "EXAMPLE RENT", None).await;
            c.detected().await;
        }
        let (amount, _, step) = c.only_series().await;
        assert_eq!(
            (amount, step),
            (d(expected), Value::Null),
            "{typed} typed, {paid:?} paid"
        );
    }
}

/// A name is no figure: the series goes on following its payments, a corrected one included.
#[tokio::test]
async fn a_renamed_series_still_follows_its_payments() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for date in ["2025-09-05", "2025-10-05", "2025-11-05", "2025-12-05"] {
        c.tx(&checking, date, "-900", "EXAMPLE RENT", None).await;
    }
    let id = c.detected().await[0].0;
    c.edit_rent(id, "Loyer", -900, "2026-01-05").await;
    picsou::db::query("UPDATE \"transaction\" SET amount = -880 WHERE account_id = $1")
        .bind(checking.id)
        .execute(&c.app.state.db)
        .await
        .unwrap();

    c.detected().await;
    assert_eq!(
        c.only_series().await,
        (d("-880"), json!("2026-01-05"), Value::Null)
    );
}

/// The detection reads every series, then writes each one back whole.
#[tokio::test]
async fn a_series_ignored_while_the_detection_runs_stays_ignored() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    // The detection goes through the payees in the order of their first payment.
    for date in ["2025-10-05", "2025-11-05", "2025-12-05"] {
        c.tx(&checking, date, "-900", "EXAMPLE RENT", None).await;
    }
    for date in ["2025-10-08", "2025-11-08", "2025-12-08"] {
        c.tx(&checking, date, "-30", "EXAMPLE GYM", None).await;
    }
    let series = c.detected().await;
    let gym = series.iter().find(|s| s.1 == "EXAMPLE GYM").unwrap().0;
    let rent = c
        .tx(&checking, "2026-01-05", "-900", "EXAMPLE RENT", None)
        .await;

    // The detection links the new rent to its series, and waits for whoever holds that row: it has
    // read every series by then.
    let mut busy = c.app.state.db.begin().await.unwrap();
    picsou::db::query("UPDATE \"transaction\" SET description = description WHERE id = $1")
        .bind(rent)
        .execute(&mut busy)
        .await
        .unwrap();
    let (run, ignored, ()) = tokio::join!(
        c.client.post("/api/recurring/detect").send(),
        async {
            c.app.wait_for_blocked(1).await;
            c.client
                .post(&format!("/api/recurring/{gym}/ignore"))
                .send()
                .await
        },
        async {
            // Long enough for the member's request to be done, or to wait for the detection.
            c.app.wait_for_blocked(1).await;
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            busy.commit().await.unwrap();
        },
    );
    assert_eq!(run.status, 200, "{}", run.text());
    assert_eq!(ignored.status, 200, "{}", ignored.text());
    let after = c.detected().await;
    let gym = after.iter().find(|s| s.0 == gym).unwrap();
    assert_eq!(gym.2, "IGNORED");
}

/// The other way round: the member's action must not write back figures read before the detection.
#[tokio::test]
async fn ignoring_a_series_keeps_what_a_detection_is_writing() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for date in ["2025-10-05", "2025-11-05", "2025-12-05"] {
        c.tx(&checking, date, "-30", "EXAMPLE GYM", None).await;
    }
    let id = c.detected().await[0].0;

    let mut detection = c.app.state.db.begin().await.unwrap();
    picsou::db::query("UPDATE recurring_series SET expected_amount = -35 WHERE id = $1")
        .bind(id)
        .execute(&mut detection)
        .await
        .unwrap();
    let path = format!("/api/recurring/{id}/ignore");
    let (ignored, ()) = tokio::join!(c.client.post(&path).send(), async {
        c.app.wait_for_blocked(1).await;
        detection.commit().await.unwrap();
    });
    assert_eq!(ignored.status, 200, "{}", ignored.text());
    assert_eq!(c.only_series().await.0, d("-35"));
}

/// 900 three times, then 1,000: the usual amount is still 900. The member corrects the due date and
/// leaves the amount alone. The second 1,000 is a price rise the payee asked for, told from 900.
#[tokio::test]
async fn a_price_rise_is_told_after_an_edit_of_the_due_date_alone() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    for (date, amount) in [
        ("2025-08-05", "-900"),
        ("2025-09-05", "-900"),
        ("2025-10-05", "-900"),
        ("2025-11-05", "-1000"),
    ] {
        c.tx(&checking, date, amount, "EXAMPLE RENT", None).await;
    }
    let id = c.detected().await[0].0;
    assert_eq!(c.only_series().await.0, d("-900"));
    c.edit_rent(id, "EXAMPLE RENT", -900, "2025-12-10").await;

    c.tx(&checking, "2025-12-05", "-1000", "EXAMPLE RENT", None)
        .await;
    c.detected().await;

    let (amount, due, step) = c.only_series().await;
    assert_eq!((amount, due), (d("-950"), json!("2026-01-05")));
    assert_eq!(num(&step).parse::<Decimal>().ok(), Some(d("-900")));
}

/// The member adds the rent by hand at 1,000, from memory. The payments are of 900: nobody changed
/// a price.
#[tokio::test]
async fn an_amount_typed_with_a_new_series_makes_no_price_step() {
    let c = ctx().await;
    let checking = c.account("Courant", AccountType::Checking).await;
    let created = c
        .client
        .post("/api/recurring")
        .json(&json!({
            "label": "EXAMPLE RENT",
            "counterparty": "EXAMPLE RENT",
            "expectedAmount": -1000,
            "cadence": "MONTHLY",
            "nextDueDate": "2026-01-05",
        }))
        .send()
        .await;
    assert_eq!(created.status, 201, "{}", created.text());
    for date in ["2025-09-05", "2025-10-05", "2025-11-05", "2025-12-05"] {
        c.tx(&checking, date, "-900", "EXAMPLE RENT", None).await;
    }

    c.detected().await;

    let (amount, _, step) = c.only_series().await;
    assert_eq!((amount, step), (d("-900"), Value::Null));
}

/// Two connections to one bank, the second a day late. The member edits the series, then drops the
/// first connection: no payment came, so what they typed stays.
#[tokio::test]
async fn an_edited_series_keeps_its_figures_when_the_older_copy_leaves() {
    for deleted in [false, true] {
        let (c, old) = with_a_rent_edited_to(-950).await;
        let new = c.account("New link", AccountType::Checking).await;
        for date in ["2025-08-06", "2025-09-06", "2025-10-06", "2025-11-06"] {
            c.tx(&new, date, "-900", "EXAMPLE RENT", None).await;
        }
        c.detected().await;

        if deleted {
            let r = c.client.delete(&format!("/api/accounts/{}", old.id));
            assert_eq!(r.send().await.status, 204);
        } else {
            c.hide(&old).await;
        }

        assert_eq!(
            c.only_series().await,
            (d("-950"), json!("2025-12-10"), Value::Null),
            "deleted: {deleted}"
        );
    }
}

/// The bank books the last payment a day later than it first said. It is the payment the member had
/// in front of them when they typed the next amount.
#[tokio::test]
async fn an_edited_series_keeps_its_figures_when_its_last_payment_is_redated() {
    let (c, _) = with_a_rent_edited_to(-950).await;
    picsou::db::query("UPDATE \"transaction\" SET date = '2025-11-06' WHERE date = '2025-11-05'")
        .execute(&c.app.state.db)
        .await
        .unwrap();

    c.detected().await;

    assert_eq!(
        c.only_series().await,
        (d("-950"), json!("2025-12-10"), Value::Null)
    );
}

/// The member types 950 for December, then ignores the rent. It is paid 900 in December and January.
/// Followed again, the series tells what was paid and the next due date, not the typed ones, which two
/// payments have passed since.
#[tokio::test]
async fn a_series_followed_again_catches_up_with_its_payments() {
    let (c, checking) = with_a_rent_edited_to(-950).await;
    let id = c.detected().await[0].0;
    let answer = async |action: &str| {
        let r = c
            .client
            .post(&format!("/api/recurring/{id}/{action}"))
            .send()
            .await;
        assert_eq!(r.status, 200, "{}", r.text());
    };
    answer("ignore").await;
    for date in ["2025-12-10", "2026-01-10"] {
        c.tx(&checking, date, "-900", "EXAMPLE RENT", None).await;
        c.detected().await;
    }

    answer("confirm").await;
    c.detected().await;

    let (amount, due, _) = c.only_series().await;
    assert_eq!((amount, due), (d("-900"), json!("2026-02-10")));
}

impl Ctx {
    async fn paid(&self, account: &Account, payee: &str, rows: &[(&str, &str)]) {
        for (date, amount) in rows {
            self.tx(account, date, amount, payee, None).await;
        }
    }

    /// The one series, once detected.
    async fn one_detected(&self) -> Value {
        self.detected().await;
        let all = self.get("/api/recurring").await;
        assert_eq!(all.as_array().unwrap().len(), 1, "{all}");
        all[0].clone()
    }
}

/// Wages by the hour, a pension with a yearly supplement, a rent received every two weeks: the dates
/// say they are regular. The same amounts spent in one shop are no subscription.
#[tokio::test]
async fn an_income_is_regular_by_its_dates_whatever_its_amounts() {
    for (cadence, dates, next_due) in [
        (
            "MONTHLY",
            ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"],
            "2026-02-05",
        ),
        (
            "MONTHLY",
            ["2025-09-30", "2025-10-31", "2025-11-28", "2025-12-31"],
            "2026-01-31",
        ),
        (
            "BIWEEKLY",
            ["2025-11-28", "2025-12-12", "2025-12-26", "2026-01-09"],
            "2026-01-23",
        ),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let amounts = ["1000", "1000", "500", "1700"];
        for (date, amount) in dates.iter().zip(amounts) {
            c.tx(&checking, date, amount, "ACME PAYROLL", None).await;
            c.tx(&checking, date, &format!("-{amount}"), "ACME SHOP", None)
                .await;
        }
        let wage = c.one_detected().await;
        assert_eq!(
            (
                wage["label"].clone(),
                wage["status"].clone(),
                wage["cadence"].clone(),
                wage["variable"].clone(),
                wage["nextDueDate"].clone(),
            ),
            (
                json!("ACME PAYROLL"),
                json!("SUGGESTED"),
                json!(cadence),
                json!(true),
                json!(next_due)
            )
        );
        assert_eq!(
            (num(&wage["amountMin"]), num(&wage["amountMax"])),
            ("500.00".to_owned(), "1700.00".to_owned())
        );
    }
}

/// Its usual amount moves with every payment, which is no raise. A steady wage that goes up is one.
#[tokio::test]
async fn a_wage_that_varies_makes_no_price_step() {
    for (last, step) in [("1700", Value::Null), ("1200", json!(1000.0))] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let steady = [("2025-10-05", "1000"), ("2025-11-05", "1000")];
        c.paid(&checking, "ACME PAYROLL", &steady).await;
        c.paid(&checking, "ACME PAYROLL", &[("2025-09-05", "1000")])
            .await;
        c.one_detected().await;
        let raised = [("2025-12-05", last), ("2026-01-05", last)];
        c.paid(&checking, "ACME PAYROLL", &raised).await;
        let wage = c.one_detected().await;
        assert_eq!(wage["lastSeenDate"], "2026-01-05", "{last}");
        assert_eq!(wage["previousAmount"].as_f64(), step.as_f64(), "{last}");
    }
}

/// Money moved between two accounts of the member varies too, and is no income.
#[tokio::test]
async fn savings_put_aside_every_month_are_no_income() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let savings = c.account("Savings", AccountType::Savings).await;
    for (date, amount) in [
        ("2025-10-05", "100"),
        ("2025-11-05", "400"),
        ("2025-12-05", "150"),
        ("2026-01-05", "300"),
    ] {
        c.tx(&savings, date, amount, "MY SAVINGS", None).await;
        c.tx(&checking, date, &format!("-{amount}"), "TO SAVINGS", None)
            .await;
    }
    assert_eq!(c.detected().await, []);
}

/// Paid on the 25th, once three days later and once five days earlier: the next one is due on the 25th,
/// and late only once it is later than the payments have been. Coming early gives no more time.
#[tokio::test]
async fn a_payment_brought_forward_moves_neither_the_next_one_nor_makes_it_late() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let wages = ["2025-09-25", "2025-10-28", "2025-11-25", "2025-12-20"];
    c.paid(&checking, "ACME PAYROLL", &wages.map(|date| (date, "1000")))
        .await;
    let on_the_5th = ["2025-10-05", "2025-11-05", "2025-12-05", "2026-01-05"];
    c.paid(
        &checking,
        "EXAMPLE GYM",
        &on_the_5th.map(|date| (date, "-30")),
    )
    .await;
    for (id, ..) in c.detected().await {
        c.follow(id).await;
    }

    let read = async || {
        // The clock moves by more than a session lasts.
        let client = c.app.login("alice", "password-1234").await;
        let all = client.get("/api/recurring").send().await.json();
        let status = |label: &str| {
            let mut series = all.as_array().unwrap().iter();
            let series = series.find(|s| s["label"] == label).unwrap();
            (
                series["nextDueDate"].clone(),
                series["runtimeStatus"].clone(),
            )
        };
        let calendar = client
            .get("/api/recurring/calendar?horizonDays=20")
            .send()
            .await
            .json();
        let dues: Vec<String> = calendar
            .as_array()
            .unwrap()
            .iter()
            .filter(|o| o["label"] == "ACME PAYROLL")
            .map(|o| o["dueDate"].as_str().unwrap().to_owned())
            .collect();
        (status("ACME PAYROLL"), status("EXAMPLE GYM"), dues)
    };
    let on = |date: &str, status: &str| (json!(date), json!(status));
    let days_later = |days: u64| {
        c.app
            .clock
            .advance(std::time::Duration::from_secs(days * 86_400));
    };

    let (wage, _, dues) = read().await;
    assert_eq!(wage, on("2026-01-25", "SCHEDULED"));
    assert_eq!(dues, ["2026-01-25"]);

    // 28 January: three days after its due date, the wage is still to come.
    days_later(13);
    let (wage, _, dues) = read().await;
    assert_eq!(wage, on("2026-01-25", "DUE_SOON"));
    assert_eq!(dues, ["2026-01-28"]);

    days_later(1);
    let (wage, _, dues) = read().await;
    assert_eq!(wage, on("2026-01-25", "LATE"));
    assert_eq!(dues, Vec::<String>::new());

    // The gym never moved from the 5th: a day is enough.
    days_later(8);
    assert_eq!(read().await.1, on("2026-02-05", "LATE"));
}

/// The bonus and the refund of expenses come from the employer too, and are no payments of the wage.
#[tokio::test]
async fn an_extra_payment_of_the_employer_does_not_hide_the_wage() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    c.paid(
        &checking,
        "ACME PAYROLL",
        &[
            ("2025-08-20", "1000"),
            ("2025-09-20", "1000"),
            ("2025-10-20", "1000"),
            ("2025-11-20", "1000"),
        ],
    )
    .await;
    let id = c.one_detected().await["id"].as_i64().unwrap();
    let bonus = c
        .tx(&checking, "2025-12-02", "3000", "ACME PAYROLL", None)
        .await;
    c.paid(&checking, "ACME PAYROLL", &[("2025-12-20", "1000")])
        .await;
    let wage = c.one_detected().await;
    assert_eq!(
        (
            wage["id"].clone(),
            wage["status"].clone(),
            num(&wage["expectedAmount"]),
            wage["nextDueDate"].clone()
        ),
        (
            json!(id),
            json!("CONFIRMED"),
            "1000.00".to_owned(),
            json!("2026-01-20")
        )
    );
    let linked: Option<i64> =
        picsou::db::query_scalar("SELECT recurring_series_id FROM \"transaction\" WHERE id = $1")
            .bind(bonus)
            .fetch_one(&c.app.state.db)
            .await
            .unwrap();
    assert_eq!(linked, None);
}

/// A yearly adjustment or a month without a bill does not end what the member follows. Two odd amounts
/// in a row do, and nobody follows the shop.
#[tokio::test]
async fn a_followed_expense_outlives_one_odd_month() {
    let usual = [
        ("2025-06-10", "-80"),
        ("2025-07-10", "-80"),
        ("2025-08-10", "-80"),
        ("2025-09-10", "-80"),
    ];
    for (name, odd, next_due) in [
        ("adjusted", vec![("2025-10-10", "-300")], "2025-11-10"),
        ("missed", vec![("2025-11-10", "-80")], "2025-12-10"),
        (
            "new price",
            vec![("2025-10-10", "-300"), ("2025-11-10", "-300")],
            "2025-10-10",
        ),
        (
            "missed twice",
            vec![("2025-11-10", "-80"), ("2026-01-10", "-80")],
            "2025-10-10",
        ),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        c.paid(&checking, "EXAMPLE ENERGY", &usual).await;
        c.one_detected().await;
        c.paid(&checking, "EXAMPLE ENERGY", &odd).await;
        c.paid(&checking, "EXAMPLE SHOP", &usual).await;
        c.paid(&checking, "EXAMPLE SHOP", &odd).await;
        let bill = c.one_detected().await;
        assert_eq!(bill["label"], "EXAMPLE ENERGY", "{name}");
        assert_eq!(bill["status"], "CONFIRMED", "{name}");
        assert_eq!(num(&bill["expectedAmount"]), "-80.00", "{name}");
        assert_eq!(bill["nextDueDate"], next_due, "{name}");
    }
}

impl Ctx {
    /// The same member some days later, logged in again: a session does not last that long.
    async fn later(self, days: u64) -> Self {
        let time = std::time::Duration::from_secs(days * 86_400);
        self.app.clock.advance(time);
        let client = self.app.login("alice", "password-1234").await;
        Self { client, ..self }
    }

    async fn dues_within(&self, horizon: u32) -> Vec<(String, String)> {
        let calendar = self
            .get(&format!("/api/recurring/calendar?horizonDays={horizon}"))
            .await;
        let text = |v: &Value| v.as_str().unwrap().to_owned();
        let dues = calendar.as_array().unwrap().iter();
        dues.map(|o| (text(&o["label"]), text(&o["dueDate"])))
            .collect()
    }

    async fn change(&self, series: &Value, changes: Value) {
        let mut body = json!({
            "label": series["label"],
            "counterparty": series["counterparty"],
            "expectedAmount": series["expectedAmount"],
            "cadence": series["cadence"],
            "nextDueDate": series["nextDueDate"],
        });
        for (key, value) in changes.as_object().unwrap() {
            body[key] = value.clone();
        }
        let path = format!("/api/recurring/{}", series["id"]);
        assert_eq!(self.client.put(&path).json(&body).send().await.status, 200);
    }

    async fn follow(&self, series: i64) {
        let path = format!("/api/recurring/{series}/confirm");
        assert_eq!(self.client.post(&path).send().await.status, 200);
    }

    async fn series_of(&self, transaction: i64) -> Option<i64> {
        picsou::db::query_scalar("SELECT recurring_series_id FROM \"transaction\" WHERE id = $1")
            .bind(transaction)
            .fetch_one(&self.app.state.db)
            .await
            .unwrap()
    }
}

const ON_THE_20TH: [&str; 4] = ["2025-09-20", "2025-10-20", "2025-11-20", "2025-12-20"];

/// Expenses refunded by the employer, an order from the phone company and a refund from a merchant come
/// a week before the usual payment, which is still to come.
#[tokio::test]
async fn an_odd_payment_before_the_usual_day_does_not_stand_for_it() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let payees = [
        ("ACME PAYROLL", "2000", "45"),
        ("EXAMPLE TELECOM", "-20", "-600"),
        ("EXAMPLE ENERGY", "-80", "210"),
    ];
    for (payee, usual, _) in payees {
        c.paid(&checking, payee, &ON_THE_20TH.map(|date| (date, usual)))
            .await;
    }
    c.detected().await;
    let mut odd_ones = Vec::new();
    for (payee, _, odd) in payees {
        odd_ones.push(c.tx(&checking, "2026-01-13", odd, payee, None).await);
    }
    c.detect().await;
    let mut dues = c.dues_within(10).await;
    dues.sort_unstable();
    let on_the_20th = |payee: &str| (payee.to_owned(), "2026-01-20".to_owned());
    assert_eq!(
        dues,
        ["ACME PAYROLL", "EXAMPLE ENERGY", "EXAMPLE TELECOM"].map(on_the_20th)
    );

    let c = c.later(5).await;
    for (payee, usual, _) in payees {
        c.paid(&checking, payee, &[("2026-01-20", usual)]).await;
    }
    c.detect().await;
    for s in c.get("/api/recurring").await.as_array().unwrap() {
        assert_eq!(s["nextDueDate"], "2026-02-20", "{}", s["label"]);
        assert_eq!(s["amountMin"], s["amountMax"], "{}", s["label"]);
    }
    for odd in odd_ones {
        assert_eq!(c.series_of(odd).await, None);
    }
}

/// Paid early with a bonus: once the usual day has passed without another payment, this one was it.
#[tokio::test]
async fn an_odd_payment_stands_for_the_usual_one_that_never_came() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    c.paid(&checking, "ACME PAYROLL", &ON_THE_20TH.map(|d| (d, "2000")))
        .await;
    c.one_detected().await;
    c.paid(&checking, "ACME PAYROLL", &[("2026-01-13", "4000")])
        .await;
    assert_eq!(c.one_detected().await["nextDueDate"], "2026-01-20");
    let c = c.later(6).await;
    let wage = c.one_detected().await;
    assert_eq!(wage["nextDueDate"], "2026-02-20");
    assert_eq!(wage["runtimeStatus"], "SCHEDULED");
}

/// Four months close to each other make no fixed wage of one that varied all year, nor a raise.
#[tokio::test]
async fn a_wage_that_settles_still_waits_for_the_member() {
    for year in [
        vec![900, 1700, 1500, 2400, 1900, 2000, 1850, 1950],
        vec![1400, 1900, 1500, 2000, 1900, 1950, 2000, 1920],
        vec![900, 2400, 1200, 1700, 1900, 2000, 1850, 1950, 2200, 2250],
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let first = day("2026-01-05") - chrono::Months::new(year.len() as u32 - 1);
        for (month, amount) in (0..).zip(&year) {
            let date = (first + chrono::Months::new(month)).to_string();
            let amount = amount.to_string();
            c.paid(&checking, "ACME PAYROLL", &[(&date, &amount)]).await;
            c.detect().await;
        }
        let wage = c.one_detected().await;
        assert_eq!(wage["status"], "SUGGESTED", "{year:?}");
        assert_eq!(wage["previousAmount"], Value::Null, "{year:?}");
        let activity = c.get("/api/recurring/activity").await;
        assert_eq!(activity, json!([]), "{year:?}");
    }
}

/// A steady wage with one month missing is only offered too, however long it was paid.
#[tokio::test]
async fn a_wage_with_a_month_missing_waits_for_the_member() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    for month in ["02", "03", "04", "05", "06", "08", "09", "10", "11", "12"] {
        let date = format!("2025-{month}-05");
        c.tx(&checking, &date, "1000", "ACME PAYROLL", None).await;
    }
    assert_eq!(c.one_detected().await["status"], "SUGGESTED");
}

/// Only an Enable Banking sync detects by itself. A payment that another one brought in counts in the
/// money received, so the calendar must not add it again while it is awaited.
#[tokio::test]
async fn a_payment_received_before_any_detection_is_no_longer_awaited() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let wages = ["2025-09-10", "2025-10-18", "2025-11-10", "2025-12-10"];
    c.paid(&checking, "ACME PAYROLL", &wages.map(|date| (date, "1000")))
        .await;
    let wage = c.one_detected().await;
    assert_eq!(wage["nextDueDate"], "2026-01-10");
    c.follow(wage["id"].as_i64().unwrap()).await;
    c.change(&wage, json!({"label": "My wage"})).await;
    let awaited = ("My wage".to_owned(), "2026-01-15".to_owned());
    c.paid(&checking, "EXAMPLE SHOP", &[("2026-01-14", "1000")])
        .await;
    c.paid(&checking, "ACME PAYROLL", &[("2026-01-14", "-30")])
        .await;
    assert_eq!(c.dues_within(5).await, [awaited]);
    c.paid(&checking, "ACME PAYROLL", &[("2026-01-14", "1000")])
        .await;
    assert_eq!(c.dues_within(5).await, []);
    let next = ("My wage".to_owned(), "2026-02-10".to_owned());
    assert_eq!(c.dues_within(31).await, [next]);
}

/// The member followed what they paid, not what the same payee now pays them.
#[tokio::test]
async fn an_income_does_not_take_over_the_confirmation_of_an_ended_expense() {
    for (amounts, usual) in [
        (vec!["200", "900", "400"], "400.00"),
        (
            vec!["200", "1900", "300", "820", "800", "810", "830"],
            "815.00",
        ),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        c.paid(&checking, "EXAMPLE PAY", &ON_THE_20TH.map(|d| (d, "-10")))
            .await;
        assert_eq!(c.one_detected().await["status"], "CONFIRMED");
        let c = c.later(420).await;
        for (months, amount) in (0..).zip(amounts.iter().rev()) {
            let date = (day("2027-03-05") - chrono::Months::new(months)).to_string();
            c.paid(&checking, "EXAMPLE PAY", &[(&date, amount)]).await;
        }
        let income = c.one_detected().await;
        assert_eq!(num(&income["expectedAmount"]), usual);
        assert_eq!(income["status"], "SUGGESTED", "{usual}");
        assert_eq!(income["autoConfirmed"], false, "{usual}");
        assert_eq!(income["previousAmount"], Value::Null, "{usual}");
    }
}

/// Older payments imported later say more about the usual day.
#[tokio::test]
async fn an_imported_history_corrects_the_due_date() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let first = ["2025-10-22", "2025-11-26", "2025-12-19"];
    c.paid(&checking, "ACME PAYROLL", &first.map(|d| (d, "1000")))
        .await;
    assert_eq!(c.one_detected().await["nextDueDate"], "2026-01-19");
    let older = ["2025-08-22", "2025-09-22"];
    c.paid(&checking, "ACME PAYROLL", &older.map(|d| (d, "1000")))
        .await;
    assert_eq!(c.one_detected().await["nextDueDate"], "2026-01-22");
}

/// The day the member typed stands until a payment comes, and after it when it came on that day.
#[tokio::test]
async fn the_day_typed_for_a_new_series_stands() {
    for (typed, last, due, paid, next) in [
        (
            "2026-01-12",
            "2026-01-12",
            "2026-02-12",
            "2026-02-12",
            "2026-03-12",
        ),
        (
            "2026-02-12",
            "2026-01-05",
            "2026-02-12",
            "2026-02-12",
            "2026-03-12",
        ),
        (
            "2026-02-08",
            "2026-01-05",
            "2026-02-08",
            "2026-02-05",
            "2026-03-05",
        ),
        // Before the one that follows the last payment, but too late for that last one.
        (
            "2026-01-17",
            "2026-01-05",
            "2026-01-17",
            "2026-02-05",
            "2026-03-05",
        ),
        // It came five days early.
        (
            "2026-01-10",
            "2026-01-05",
            "2026-02-05",
            "2026-02-05",
            "2026-03-05",
        ),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let gym = json!({
            "label": "EXAMPLE GYM", "expectedAmount": -50, "cadence": "MONTHLY", "nextDueDate": typed
        });
        let created = c.client.post("/api/recurring").json(&gym).send().await;
        assert_eq!(created.status, 201);
        let earlier = ["2025-10-05", "2025-11-05", "2025-12-05", last];
        c.paid(&checking, "EXAMPLE GYM", &earlier.map(|date| (date, "-50")))
            .await;
        for _ in 0..2 {
            assert_eq!(c.one_detected().await["nextDueDate"], due, "{typed}");
        }
        let c = c.later(29).await;
        c.paid(&checking, "EXAMPLE GYM", &[(paid, "-50")]).await;
        assert_eq!(c.one_detected().await["nextDueDate"], next, "{typed}");
    }
}

/// Paid on the last day of the month, whose amount alone the member corrected in February.
#[tokio::test]
async fn an_amount_typed_in_february_does_not_move_the_last_day_of_the_month() {
    let c = ctx().await.later(20).await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let rents = ["2025-11-30", "2025-12-31", "2026-01-31"];
    c.paid(&checking, "EXAMPLE RENT", &rents.map(|date| (date, "-700")))
        .await;
    let rent = c.one_detected().await;
    assert_eq!(rent["nextDueDate"], "2026-02-28");
    c.change(&rent, json!({"expectedAmount": -720})).await;
    let c = c.later(26).await;
    c.paid(&checking, "EXAMPLE RENT", &[("2026-02-28", "-720")])
        .await;
    assert_eq!(c.one_detected().await["nextDueDate"], "2026-03-31");
}

/// The margin was measured around another day than the one the member typed.
#[tokio::test]
async fn a_due_date_typed_by_the_member_is_late_the_day_after() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let wages = ["2025-09-25", "2025-10-28", "2025-11-25", "2025-12-25"];
    c.paid(&checking, "ACME PAYROLL", &wages.map(|date| (date, "1000")))
        .await;
    let wage = c.one_detected().await;
    c.change(&wage, json!({"nextDueDate": "2026-01-16"})).await;
    let c = c.later(2).await;
    assert_eq!(c.one_detected().await["runtimeStatus"], "LATE");
}

/// What a card or a loan receives pays it back, even when Picsou does not see where the money came
/// from.
#[tokio::test]
async fn paying_back_a_debt_is_no_income() {
    let paid_back = [
        ("2025-10-05", "310"),
        ("2025-11-05", "1240"),
        ("2025-12-05", "95"),
        ("2026-01-05", "780"),
    ];
    for debt in [
        AccountType::CreditCard,
        AccountType::Loan,
        AccountType::PeerLoan,
    ] {
        let c = ctx().await;
        let account = c.account("Debt", debt).await;
        c.paid(&account, "PAYMENT RECEIVED", &paid_back).await;
        assert_eq!(c.detected().await, [], "{debt:?}");
    }
}

/// Expenses refunded a day or two before the wage are not the wage either.
#[tokio::test]
async fn a_refund_just_before_the_usual_day_does_not_stand_for_the_wage() {
    for usual in ["16", "17"] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        for month in ["2025-09", "2025-10", "2025-11", "2025-12"] {
            let date = format!("{month}-{usual}");
            c.paid(&checking, "ACME PAYROLL", &[(&date, "2000")]).await;
        }
        c.one_detected().await;
        c.paid(&checking, "ACME PAYROLL", &[("2026-01-15", "45")])
            .await;
        let wage = c.one_detected().await;
        assert_eq!(wage["nextDueDate"], format!("2026-01-{usual}"));
        assert_eq!(num(&wage["amountMin"]), "2000.00");
    }
}

/// A refund of the same amount, one in part, and an insurer that pays back more often than it is paid.
#[tokio::test]
async fn what_a_followed_payee_pays_back_is_never_its_payment() {
    let often = vec![
        ("2025-12-03", "20"),
        ("2025-12-09", "40"),
        ("2025-12-29", "10"),
        ("2026-01-06", "70"),
        ("2026-01-12", "30"),
        ("2026-01-14", "50"),
    ];
    for refunds in [
        vec![("2026-01-13", "80")],
        vec![("2026-01-13", "55")],
        often,
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        c.paid(
            &checking,
            "EXAMPLE HEALTH",
            &ON_THE_20TH.map(|d| (d, "-80")),
        )
        .await;
        c.one_detected().await;
        let mut back = Vec::new();
        for (date, amount) in &refunds {
            back.push(c.tx(&checking, date, amount, "EXAMPLE HEALTH", None).await);
        }
        assert_eq!(
            c.one_detected().await["nextDueDate"],
            "2026-01-20",
            "{refunds:?}"
        );
        let c = c.later(6).await;
        c.paid(&checking, "EXAMPLE HEALTH", &[("2026-01-20", "-80")])
            .await;
        let premium = c.one_detected().await;
        assert_eq!(premium["nextDueDate"], "2026-02-20", "{refunds:?}");
        assert_eq!(num(&premium["amountMax"]), "-80.00", "{refunds:?}");
        for refund in back {
            assert_eq!(c.series_of(refund).await, None, "{refunds:?}");
        }
    }
}

/// Received before its due date or on it, the payment already counts in the money of the month.
#[tokio::test]
async fn a_payment_received_early_or_on_time_is_no_longer_awaited() {
    for (usual, paid) in [("18", "2026-01-14"), ("15", "2026-01-15")] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        for month in ["2025-09", "2025-10", "2025-11", "2025-12"] {
            let date = format!("{month}-{usual}");
            c.paid(&checking, "ACME PAYROLL", &[(&date, "2000")]).await;
        }
        c.one_detected().await;
        let due = |month: &str| ("ACME PAYROLL".to_owned(), format!("2026-{month}-{usual}"));
        assert_eq!(c.dues_within(35).await, [due("01"), due("02")]);
        c.paid(&checking, "ACME PAYROLL", &[(paid, "2000")]).await;
        assert_eq!(c.dues_within(35).await, [due("02")], "{usual}");
    }
}

/// Two weeks before the usual day, a bonus is no wage. Neither is the copy of the last one that a second
/// connection dates a day later.
#[tokio::test]
async fn a_payment_far_from_the_due_date_does_not_stand_for_the_awaited_one() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let second = c.account("Second", AccountType::Checking).await;
    let wages = [
        ("2025-08-20", "1800"),
        ("2025-09-20", "2200"),
        ("2025-10-20", "1900"),
        ("2025-11-23", "2100"),
        ("2025-12-20", "2000"),
    ];
    c.paid(&checking, "ACME PAYROLL", &wages).await;
    let id = c.one_detected().await["id"].as_i64().unwrap();
    c.follow(id).await;
    c.paid(&checking, "ACME PAYROLL", &[("2026-01-06", "1200")])
        .await;
    c.detect().await;
    c.paid(&second, "ACME PAYROLL", &[("2025-12-21", "2000")])
        .await;
    let c = c.later(6).await;
    let awaited = ("ACME PAYROLL".to_owned(), "2026-01-21".to_owned());
    assert_eq!(c.dues_within(10).await, [awaited]);
}

#[tokio::test]
async fn the_calendar_keeps_the_last_day_of_the_month_after_february() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let rents = ["2025-09-30", "2025-10-31", "2025-11-30", "2025-12-31"];
    c.paid(&checking, "EXAMPLE RENT", &rents.map(|d| (d, "-700")))
        .await;
    c.one_detected().await;
    let dues = c.dues_within(140).await;
    let dues: Vec<&str> = dues.iter().map(|(_, date)| date.as_str()).collect();
    let last_days = [
        "2026-01-31",
        "2026-02-28",
        "2026-03-31",
        "2026-04-30",
        "2026-05-31",
    ];
    assert_eq!(dues, last_days);
}

/// The bank starts to put a reference in the text of a wage that starts to vary, a lot or a little.
#[tokio::test]
async fn a_wage_that_starts_to_vary_is_followed_through_new_references() {
    for varying in [["1700", "500", "1400"], ["1300", "1700", "1500"]] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let steady = ["2025-08-05", "2025-09-05", "2025-10-05"];
        let steady = steady.map(|date| (date, "VIR SEPA ACME PAYROLL"));
        c.described(&checking, "1000", &steady).await;
        for (amount, (date, text)) in varying.iter().zip([
            ("2025-11-05", "VIR SEPA ACME PAYROLL Réf AB001"),
            ("2025-12-05", "VIR SEPA ACME PAYROLL Réf AB002"),
            ("2026-01-05", "VIR SEPA ACME PAYROLL Réf AB003"),
        ]) {
            c.described(&checking, amount, &[(date, text)]).await;
        }
        let wage = c.one_detected().await;
        assert_eq!(wage["lastSeenDate"], "2026-01-05", "{varying:?}");
        assert_eq!(wage["nextDueDate"], "2026-02-05", "{varying:?}");
        assert_eq!(wage["status"], "SUGGESTED", "{varying:?}");
    }
}

/// An older payment of another amount, under another reference, is no reason to doubt a steady wage.
#[tokio::test]
async fn a_steady_wage_does_not_answer_for_an_older_reference() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let months = ["2025-09", "2025-10", "2025-11", "2025-12", "2026-01"];
    let steady = months.map(|month| format!("{month}-05"));
    let steady = steady.each_ref();
    let steady = steady.map(|date| (date.as_str(), "VIR SEPA ACME PAYROLL Réf AB001"));
    let older = [("2025-07-05", "VIR SEPA ACME PAYROLL Réf CD002")];
    c.described(&checking, "900", &older).await;
    c.described(&checking, "500", &steady).await;
    let wage = c.one_detected().await;
    assert_eq!(wage["status"], "CONFIRMED");
    assert_eq!(num(&wage["amountMax"]), "500.00");
}

/// Two contracts with one employer: the second one varies, and is not lost beside the steady one.
#[tokio::test]
async fn a_varying_income_is_found_beside_a_steady_one_of_the_same_payee() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let months = ["2025-10", "2025-11", "2025-12", "2026-01"];
    for (month, hours) in months.iter().zip(["900", "1700", "1500", "2400"]) {
        let (fixed, varying) = (format!("{month}-05"), format!("{month}-12"));
        c.described(
            &checking,
            "500",
            &[(&fixed, "VIR SEPA ACME PAYROLL Réf AB001")],
        )
        .await;
        c.described(
            &checking,
            hours,
            &[(&varying, "VIR SEPA ACME PAYROLL Réf CD002")],
        )
        .await;
    }
    c.detect().await;
    let all = c.get("/api/recurring").await;
    let mut dues: Vec<_> = all.as_array().unwrap().iter().collect();
    dues.sort_by_key(|s| s["nextDueDate"].as_str());
    let dues: Vec<_> = dues
        .iter()
        .map(|s| (s["nextDueDate"].as_str().unwrap(), &s["status"]))
        .collect();
    assert_eq!(
        dues,
        [
            ("2026-02-05", &json!("CONFIRMED")),
            ("2026-02-12", &json!("SUGGESTED"))
        ]
    );
}

/// Money from the member's other account, once they said it is an income, stays one when Picsou starts to
/// see that account.
#[tokio::test]
async fn an_income_the_member_follows_may_be_a_transfer() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let other = c.account("Other", AccountType::Checking).await;
    let received = [
        ("2025-09-05", "900"),
        ("2025-10-05", "1700"),
        ("2025-11-05", "1500"),
        ("2025-12-05", "2400"),
    ];
    c.paid(&checking, "JANE EXAMPLE", &received).await;
    let id = c.one_detected().await["id"].as_i64().unwrap();
    c.follow(id).await;
    c.paid(&checking, "JANE EXAMPLE", &[("2026-01-05", "800")])
        .await;
    c.paid(&other, "TO JANE", &[("2026-01-05", "-800")]).await;
    assert_eq!(c.one_detected().await["lastSeenDate"], "2026-01-05");
}

/// One odd amount ends a series that the member did not say they follow.
#[tokio::test]
async fn a_suggested_expense_does_not_outlive_an_odd_month() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let bills = [
        ("2025-09-05", "-50"),
        ("2025-10-05", "-65"),
        ("2025-11-05", "-50"),
        ("2025-12-05", "-65"),
    ];
    c.paid(&checking, "EXAMPLE SHOP", &bills).await;
    assert_eq!(c.one_detected().await["status"], "SUGGESTED");
    c.paid(&checking, "EXAMPLE SHOP", &[("2026-01-05", "-300")])
        .await;
    assert_eq!(c.one_detected().await["lastSeenDate"], "2025-12-05");
}

/// The bank puts a new reference in each payment, but none in what the payee pays back.
#[tokio::test]
async fn a_refund_without_a_reference_does_not_send_a_followed_series_back() {
    for (usual, back) in [("-80", "15"), ("2000", "-100")] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let plain = ["2025-06-05", "2025-07-05", "2025-08-05", "2025-09-05"];
        let plain = plain.map(|date| (date, "VIR SEPA EXAMPLE PAYEE"));
        c.described(&checking, usual, &plain).await;
        for (date, text) in [
            ("2025-10-05", "VIR SEPA EXAMPLE PAYEE Réf AB001"),
            ("2025-11-05", "VIR SEPA EXAMPLE PAYEE Réf AB002"),
            ("2025-12-05", "VIR SEPA EXAMPLE PAYEE Réf AB003"),
            ("2026-01-05", "VIR SEPA EXAMPLE PAYEE Réf AB004"),
        ] {
            c.described(&checking, usual, &[(date, text)]).await;
        }
        assert_eq!(c.one_detected().await["status"], "CONFIRMED");
        let refund = [("2026-01-14", "VIR SEPA EXAMPLE PAYEE")];
        c.described(&checking, back, &refund).await;
        let series = c.one_detected().await;
        assert_eq!(series["lastSeenDate"], "2026-01-05", "{usual}");
        assert_eq!(series["nextDueDate"], "2026-02-05", "{usual}");
    }
}

/// An older version of Picsou counted the refund as a payment.
#[tokio::test]
async fn a_refund_already_counted_does_not_turn_the_series_around() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    c.paid(
        &checking,
        "EXAMPLE ENERGY",
        &ON_THE_20TH.map(|d| (d, "-80")),
    )
    .await;
    let id = c.one_detected().await["id"].as_i64().unwrap();
    let refund = c
        .tx(&checking, "2026-01-04", "15", "EXAMPLE ENERGY", None)
        .await;
    picsou::db::query("UPDATE \"transaction\" SET recurring_series_id = $1 WHERE id = $2")
        .bind(id)
        .bind(refund)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let c = c.later(6).await;
    c.paid(&checking, "EXAMPLE ENERGY", &[("2026-01-20", "-80")])
        .await;
    let bill = c.one_detected().await;
    assert_eq!(bill["nextDueDate"], "2026-02-20");
    assert_eq!(num(&bill["expectedAmount"]), "-80.00");
}

/// The payee pays on the usual day instead of the member, for good or now and then.
#[tokio::test]
async fn a_followed_payee_may_pay_in_turn() {
    for (known, since) in [
        (vec!["-50", "-50", "-50"], vec!["50", "50", "50", "50"]),
        (vec!["-50", "50", "-50", "50", "-50", "-50"], vec!["-50"]),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let mut date = day("2025-07-05");
        for amounts in [&known, &since] {
            for amount in amounts {
                c.paid(&checking, "EXAMPLE CLUB", &[(&date.to_string(), amount)])
                    .await;
                date = date + chrono::Months::new(1);
            }
            let series = c.one_detected().await;
            c.follow(series["id"].as_i64().unwrap()).await;
        }
        let last = &c.get("/api/recurring").await[0]["lastSeenDate"];
        assert_eq!(*last, "2026-01-05", "{known:?}");
    }
}

/// What a friend pays back now and then has no rhythm, even if a few of the dates seem to. A wage has
/// one from its first import on, bonus included.
#[tokio::test]
async fn repayments_at_any_date_are_no_income() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let repaid = [
        ("2025-01-05", "10"),
        ("2025-04-26", "30"),
        ("2025-07-23", "250"),
        ("2025-08-05", "210"),
        ("2025-12-09", "300"),
    ];
    c.paid(&checking, "JANE EXAMPLE", &repaid).await;
    let seldom = [
        ("2025-01-20", "40"),
        ("2025-04-10", "25"),
        ("2025-07-21", "90"),
        ("2026-01-08", "15"),
    ];
    c.paid(&checking, "JOHN EXAMPLE", &seldom).await;
    let wages = [
        ("2025-08-05", "900"),
        ("2025-09-05", "1700"),
        ("2025-10-05", "1500"),
        ("2025-11-05", "2400"),
        ("2025-12-05", "1100"),
        ("2025-12-18", "3000"),
        ("2026-01-05", "1900"),
    ];
    c.paid(&checking, "ACME PAYROLL", &wages).await;
    let wage = c.one_detected().await;
    assert_eq!(wage["label"], "ACME PAYROLL");
    assert_eq!(wage["nextDueDate"], "2026-02-05");
}

/// The calendar reads the payments as the detection does, even when none ran since they came.
#[tokio::test]
async fn the_calendar_does_not_wait_for_a_detection() {
    let named = |date: &str| ("ACME PAYROLL".to_owned(), date.to_owned());

    // The first month was not a full one. Expenses are paid back the day before the wage.
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let wages = [
        ("2025-08-16", "600"),
        ("2025-09-16", "2000"),
        ("2025-10-16", "2100"),
        ("2025-11-16", "2050"),
        ("2025-12-16", "1950"),
    ];
    c.paid(&checking, "ACME PAYROLL", &wages).await;
    let id = c.one_detected().await["id"].as_i64().unwrap();
    c.follow(id).await;
    c.paid(&checking, "ACME PAYROLL", &[("2026-01-15", "400")])
        .await;
    assert_eq!(c.dues_within(10).await, [named("2026-01-16")]);
    c.detect().await;
    assert_eq!(c.dues_within(10).await, [named("2026-01-16")]);

    // The bonus comes with the wage, on its day.
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let wages = ["2025-09-14", "2025-10-17", "2025-11-14", "2025-12-14"];
    c.paid(&checking, "ACME PAYROLL", &wages.map(|d| (d, "2000")))
        .await;
    c.one_detected().await;
    c.paid(&checking, "ACME PAYROLL", &[("2026-01-14", "4000")])
        .await;
    assert_eq!(c.dues_within(5).await, []);

    // Two payments since the last detection.
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let wages = ["2025-09-10", "2025-10-14", "2025-11-10", "2025-12-10"];
    c.paid(&checking, "ACME PAYROLL", &wages.map(|d| (d, "2000")))
        .await;
    c.one_detected().await;
    let c = c.later(29).await;
    let since = [("2026-01-12", "2000"), ("2026-02-12", "2000")];
    c.paid(&checking, "ACME PAYROLL", &since).await;
    assert_eq!(c.dues_within(20).await, []);
}

/// Two contracts of one insurer: each waits for its own payment.
#[tokio::test]
async fn the_payment_of_one_contract_does_not_settle_the_other() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    for month in ["2025-09", "2025-10", "2025-11", "2025-12"] {
        let (car, home) = (format!("{month}-15"), format!("{month}-18"));
        c.described(
            &checking,
            "-55",
            &[(&car, "PRLV SEPA EXAMPLE INSURER Réf CD002")],
        )
        .await;
        c.described(
            &checking,
            "-50",
            &[(&home, "PRLV SEPA EXAMPLE INSURER Réf AB001")],
        )
        .await;
    }
    assert_eq!(c.detected().await.len(), 2);
    let car = [("2026-01-15", "PRLV SEPA EXAMPLE INSURER Réf CD002")];
    c.described(&checking, "-55", &car).await;
    let dues = c.dues_within(10).await;
    let dues: Vec<&str> = dues.iter().map(|(_, date)| date.as_str()).collect();
    assert_eq!(dues, ["2026-01-18"]);
}

/// Two payments a year apart are enough: a third takes another year to come. The amount to expect is the
/// last one, since a median would follow a new price years later, unless they are too far apart.
#[tokio::test]
async fn a_payment_made_once_a_year_is_suggested() {
    for (name, payments, amount, next_due) in [
        (
            "an insurance that goes up",
            vec![("2024-03-10", "-500"), ("2025-03-10", "-540")],
            "-540.00",
            "2026-03-10",
        ),
        (
            "a tax, some days later than the year before",
            vec![("2024-10-15", "-900"), ("2025-10-24", "-910")],
            "-910.00",
            "2026-10-24",
        ),
        (
            "a bonus, whatever its amounts from the third one on",
            vec![
                ("2023-12-20", "1000"),
                ("2024-12-20", "1500"),
                ("2025-12-19", "2500"),
            ],
            "1500.00",
            "2026-12-20",
        ),
        (
            "a fee due on 29 February",
            vec![("2024-02-29", "-30"), ("2025-02-28", "-30")],
            "-30.00",
            "2026-02-28",
        ),
        (
            "a due last month, a few days late",
            vec![("2024-01-08", "-60"), ("2025-01-08", "-60")],
            "-60.00",
            "2026-01-08",
        ),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        c.paid(&checking, "EXAMPLE PAYEE", &payments).await;
        for _ in 0..2 {
            let found = c.one_detected().await;
            assert_eq!(found["cadence"], "YEARLY", "{name}");
            assert_eq!(found["status"], "SUGGESTED", "{name}");
            assert_eq!(num(&found["expectedAmount"]), amount, "{name}");
            assert_eq!(found["nextDueDate"], next_due, "{name}");
        }
    }
}

/// The reference that a bank adds to each direct debit does not hide the payee.
#[tokio::test]
async fn a_yearly_payment_is_seen_through_a_reference_that_changes() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let dates = ["2024-06-02", "2025-06-02"];
    c.changing(&checking, "-120", "EXAMPLE CLUB", &dates).await;
    let club = c.one_detected().await;
    assert_eq!(club["label"], "Example Club");
    assert_eq!(club["cadence"], "YEARLY");
}

/// Two payments say little, so anything that contradicts a yearly rhythm is enough to leave them out.
#[tokio::test]
async fn two_payments_a_year_apart_are_not_always_yearly() {
    for (name, payments) in [
        (
            "amounts too far apart",
            vec![("2024-07-10", "-40"), ("2025-07-10", "-90")],
        ),
        (
            "an income too, while there are two of them",
            vec![("2024-07-10", "1000"), ("2025-07-10", "2500")],
        ),
        (
            "three weeks from the day of the year before",
            vec![("2024-07-10", "-40"), ("2025-07-31", "-40")],
        ),
        (
            "a payee paid at another time too",
            vec![
                ("2024-07-10", "-40"),
                ("2024-11-02", "-40"),
                ("2025-07-10", "-40"),
            ],
        ),
        (
            "a refund",
            vec![("2024-07-10", "-40"), ("2025-07-10", "40")],
        ),
        (
            "not paid again this year",
            vec![("2023-12-20", "-40"), ("2024-12-20", "-40")],
        ),
        ("only once", vec![("2025-07-10", "-40")]),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        c.paid(&checking, "EXAMPLE SHOP", &payments).await;
        assert_eq!(c.detected().await, [], "{name}");
    }

    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let savings = c.account("Savings", AccountType::Savings).await;
    let card = c.account("Card", AccountType::CreditCard).await;
    for date in ["2024-07-10", "2025-07-10"] {
        c.tx(&checking, date, "-300", "To savings", None).await;
        c.tx(&savings, date, "300", "From checking", None).await;
        c.tx(&card, date, "80", "Payment received", None).await;
    }
    assert_eq!(c.detected().await, []);
}

/// Once followed, it stays so when the price changes, or when one year is out of line with the others.
#[tokio::test]
async fn a_followed_yearly_payment_follows_its_price() {
    for (amount, expected, before) in [("-120", "-120.00", Some(-100.0)), ("-300", "-100.00", None)]
    {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let paid = [("2024-02-10", "-100"), ("2025-02-10", "-100")];
        c.paid(&checking, "EXAMPLE INSURANCE", &paid).await;
        let insurance = c.one_detected().await;
        c.follow(insurance["id"].as_i64().unwrap()).await;
        let due = ("EXAMPLE INSURANCE".to_owned(), "2026-02-10".to_owned());
        assert_eq!(c.dues_within(30).await, [due]);

        let c = c.later(28).await;
        c.paid(&checking, "EXAMPLE INSURANCE", &[("2026-02-10", amount)])
            .await;
        let insurance = c.one_detected().await;
        assert_eq!(insurance["status"], "CONFIRMED", "{amount}");
        assert_eq!(insurance["nextDueDate"], "2027-02-10", "{amount}");
        assert_eq!(num(&insurance["expectedAmount"]), expected, "{amount}");
        assert_eq!(insurance["previousAmount"].as_f64(), before, "{amount}");
    }
}

/// Once followed, it may come weeks from its date, and the payee may ask for something else in between.
/// Neither keeps the payment of the year from being counted, and what is asked in between is not it.
#[tokio::test]
async fn a_followed_yearly_payment_may_come_late_or_beside_a_fee() {
    for (name, fee, paid, next_due) in [
        ("three weeks late", None, "2026-03-05", "2027-02-10"),
        ("two months early", None, "2025-12-12", "2027-02-10"),
        ("a fee", Some("2025-07-01"), "2026-02-10", "2027-02-10"),
        (
            "a fee soon before",
            Some("2026-01-10"),
            "2026-02-10",
            "2027-02-10",
        ),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let before = [("2024-02-10", "-100"), ("2025-02-10", "-100")];
        c.paid(&checking, "EXAMPLE INSURANCE", &before).await;
        let id = c.one_detected().await["id"].as_i64().unwrap();
        c.follow(id).await;
        if let Some(date) = fee {
            let fee = c
                .tx(&checking, date, "-20", "EXAMPLE INSURANCE", None)
                .await;
            assert_eq!(
                c.one_detected().await["nextDueDate"],
                "2026-02-10",
                "{name}"
            );
            assert_eq!(c.series_of(fee).await, None, "{name}");
        }

        let c = c.later(55).await;
        c.paid(&checking, "EXAMPLE INSURANCE", &[(paid, "-100")])
            .await;
        let insurance = c.one_detected().await;
        assert_eq!(insurance["status"], "CONFIRMED", "{name}");
        assert_eq!(insurance["cadence"], "YEARLY", "{name}");
        assert_eq!(insurance["nextDueDate"], next_due, "{name}");
        assert_eq!(num(&insurance["expectedAmount"]), "-100.00", "{name}");
        assert_eq!(num(&insurance["amountMax"]), "-100.00", "{name}");
    }
}

/// A refusal lasts from one year to the next.
#[tokio::test]
async fn an_ignored_yearly_payment_stays_ignored() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let paid = [("2024-02-10", "-100"), ("2025-02-10", "-100")];
    c.paid(&checking, "EXAMPLE HOTEL", &paid).await;
    let id = c.one_detected().await["id"].as_i64().unwrap();
    let path = format!("/api/recurring/{id}/ignore");
    assert_eq!(c.client.post(&path).send().await.status, 200);
    let c = c.later(28).await;
    c.paid(&checking, "EXAMPLE HOTEL", &[("2026-02-10", "-100")])
        .await;
    assert_eq!(c.one_detected().await["status"], "IGNORED");
}

/// The member typed a monthly payment to a payee they also pay once a year: two payments do not say that
/// they are wrong.
#[tokio::test]
async fn a_yearly_payment_does_not_change_a_followed_monthly_one() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    c.typed("EXAMPLE GYM", None, -30, "2026-02-01").await;
    let paid = [("2024-09-01", "-45"), ("2025-09-01", "-45")];
    c.paid(&checking, "EXAMPLE GYM", &paid).await;
    let gym = c.one_detected().await;
    assert_eq!(gym["cadence"], "MONTHLY");
    assert_eq!(gym["status"], "CONFIRMED");
    assert_eq!(num(&gym["expectedAmount"]), "-30.00");
}

/// Nor do two payments left of a monthly series that the member follows under another name.
#[tokio::test]
async fn what_is_left_of_a_followed_monthly_series_does_not_make_it_yearly() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    c.typed("Sport", None, -45, "2026-02-01").await;
    let id = c.one_detected().await["id"].as_i64().unwrap();
    let paid = [("2024-09-01", "-45"), ("2025-09-01", "-45")];
    c.paid(&checking, "EXAMPLE GYM", &paid).await;
    picsou::db::query("UPDATE \"transaction\" SET recurring_series_id = $1")
        .bind(id)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let sport = c.one_detected().await;
    assert_eq!(sport["cadence"], "MONTHLY");
    assert_eq!(sport["nextDueDate"], "2026-02-01");
}

/// The recent payments are read first, as before: what is older neither hides nor changes their series.
#[tokio::test]
async fn older_payments_do_not_change_a_series_of_the_last_year() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    // Another rhythm until the end of 2024, then every month.
    for date in ["2024-02-03", "2024-02-17", "2024-06-20", "2024-10-01"] {
        c.tx(&checking, date, "-90", "EXAMPLE ENERGY", None).await;
    }
    c.paid(
        &checking,
        "EXAMPLE ENERGY",
        &ON_THE_20TH.map(|date| (date, "-50")),
    )
    .await;
    let energy = c.one_detected().await;
    assert_eq!(energy["cadence"], "MONTHLY");
    assert_eq!(energy["status"], "CONFIRMED");
    assert_eq!(energy["nextDueDate"], "2026-01-20");
    assert_eq!(num(&energy["amountMin"]), "-50.00");
}

impl Ctx {
    async fn retype(&self, payee: &str, tx_type: &str) {
        picsou::db::query(&format!(
            "UPDATE \"transaction\" SET tx_type = '{tx_type}' WHERE counterparty = $1"
        ))
        .bind(payee)
        .execute(&self.app.state.db)
        .await
        .unwrap();
    }

    /// Three monthly payments that vary, so their series is only suggested.
    async fn varying_income(&self, account: &Account, payee: &str) {
        for (date, amount) in [
            ("2025-10-05", "10"),
            ("2025-11-05", "20"),
            ("2025-12-05", "15"),
        ] {
            self.tx(account, date, amount, payee, None).await;
        }
    }

    /// The label and status of each series, by label.
    async fn statuses(&self) -> Vec<(String, String)> {
        let series = self.detected().await.into_iter();
        let mut statuses: Vec<_> = series.map(|(_, label, status)| (label, status)).collect();
        statuses.sort();
        statuses
    }
}

#[tokio::test]
async fn dividends_are_not_suggested_as_a_recurring_payment() {
    let c = ctx().await;
    let broker = c.account("Broker", AccountType::CompteTitres).await;
    for payee in ["EXAMPLE SHARE", "EXAMPLE RENT"] {
        for (date, amount) in [
            ("2025-03-10", "10"),
            ("2025-06-10", "20"),
            ("2025-09-10", "15"),
            ("2025-12-10", "30"),
        ] {
            c.tx(&broker, date, amount, payee, None).await;
        }
    }
    c.retype("EXAMPLE SHARE", "DIVIDEND").await;
    c.retype("EXAMPLE RENT", "DEPOSIT").await;
    assert_eq!(c.statuses().await, [due("EXAMPLE RENT", "SUGGESTED")]);
}

/// Suggested before dividends were left out: only what nobody answered or edited goes, and only when
/// all of it is dividends.
#[tokio::test]
async fn a_dividend_suggestion_goes_unless_the_member_answered_or_edited_it() {
    let c = ctx().await;
    let broker = c.account("Broker", AccountType::CompteTitres).await;
    let payees = [
        "CONFIRMED",
        "EDITED",
        "FILED",
        "IGNORED",
        "MIXED",
        "UNANSWERED",
    ];
    let income = c.category("Example income", "INCOME", None).await;
    for payee in payees {
        c.varying_income(&broker, payee).await;
    }
    for date in ["2025-10-05", "2025-11-05", "2025-12-05"] {
        c.tx(&broker, date, "10", "AUTOMATIC", None).await;
    }
    for (id, label, _) in c.detected().await {
        let r = match label.as_str() {
            "CONFIRMED" => c.client.post(&format!("/api/recurring/{id}/confirm")),
            "IGNORED" => c.client.post(&format!("/api/recurring/{id}/ignore")),
            "EDITED" => c.client.put(&format!("/api/recurring/{id}")).json(
                &json!({"label": label, "expectedAmount": 40, "cadence": "MONTHLY", "nextDueDate": "2026-01-20"}),
            ),
            "FILED" => {
                let series = c.get("/api/recurring").await;
                let stored = series.as_array().unwrap().iter().find(|s| s["id"] == id).unwrap();
                c.client.put(&format!("/api/recurring/{id}")).json(&json!({
                    "label": label, "counterparty": stored["counterparty"],
                    "expectedAmount": stored["expectedAmount"], "cadence": stored["cadence"],
                    "nextDueDate": stored["nextDueDate"], "categoryId": income,
                }))
            }
            _ => continue,
        };
        assert_eq!(r.send().await.status, 200, "{label}");
    }
    for payee in payees.into_iter().chain(["AUTOMATIC"]) {
        c.retype(payee, "DIVIDEND").await;
    }
    picsou::db::query(
        "UPDATE \"transaction\" SET tx_type = NULL WHERE counterparty = 'MIXED' AND date = '2025-10-05'",
    )
    .execute(&c.app.state.db)
    .await
    .unwrap();

    let kept = [
        due("AUTOMATIC", "CONFIRMED"),
        due("CONFIRMED", "CONFIRMED"),
        due("EDITED", "SUGGESTED"),
        due("FILED", "SUGGESTED"),
        due("IGNORED", "IGNORED"),
        due("MIXED", "SUGGESTED"),
    ];
    assert_eq!(c.statuses().await, kept);
    assert_eq!(c.statuses().await, kept, "a second run changes nothing");

    // A new payment must not end the edit, or the next run would delete the suggestion.
    c.tx(&broker, "2026-01-05", "25", "EDITED", None).await;
    c.retype("EDITED", "DIVIDEND").await;
    c.detected().await;
    assert_eq!(c.statuses().await, kept, "nor does a new payment");
}

/// With nothing else to detect, and without touching what another member has.
#[tokio::test]
async fn the_only_series_of_a_member_goes_when_it_is_a_dividend_suggestion() {
    let c = ctx().await;
    let broker = c.account("Broker", AccountType::CompteTitres).await;
    c.varying_income(&broker, "EXAMPLE SHARE").await;
    assert_eq!(c.statuses().await, [due("EXAMPLE SHARE", "SUGGESTED")]);
    c.retype("EXAMPLE SHARE", "DIVIDEND").await;

    c.app.create_member("bob", "password-1234").await;
    let bob = c.app.login("bob", "password-1234").await;
    let r = bob.post("/api/recurring/detect").send().await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(c.get("/api/recurring").await.as_array().unwrap().len(), 1);

    assert!(c.statuses().await.is_empty());
}

/// The older payments may have no type: only the recent ones are recognised as dividends.
#[tokio::test]
async fn a_confirmed_dividend_series_keeps_following_its_payee() {
    for older_are_typed in [true, false] {
        let c = ctx().await;
        let broker = c.account("Broker", AccountType::CompteTitres).await;
        c.varying_income(&broker, "EXAMPLE SHARE").await;
        let (id, ..) = c.detected().await.pop().unwrap();
        let r = c.client.post(&format!("/api/recurring/{id}/confirm"));
        assert_eq!(r.send().await.status, 200);

        if older_are_typed {
            c.retype("EXAMPLE SHARE", "DIVIDEND").await;
        }
        let new = c
            .tx(&broker, "2026-01-05", "25", "EXAMPLE SHARE", None)
            .await;
        picsou::db::query("UPDATE \"transaction\" SET tx_type = 'DIVIDEND' WHERE id = $1")
            .bind(new)
            .execute(&c.app.state.db)
            .await
            .unwrap();
        c.varying_income(&broker, "OTHER SHARE").await;
        c.retype("OTHER SHARE", "DIVIDEND").await;
        assert_eq!(c.statuses().await, [due("EXAMPLE SHARE", "CONFIRMED")]);
        assert_eq!(c.linked(id, "EXAMPLE SHARE").await, 4, "{older_are_typed}");
        let series = c.get("/api/recurring").await;
        assert_eq!(series[0]["nextDueDate"], "2026-02-05", "{older_are_typed}");
    }
}

#[tokio::test]
async fn a_dividend_series_typed_by_hand_takes_its_payments() {
    let c = ctx().await;
    let broker = c.account("Broker", AccountType::CompteTitres).await;
    c.typed("Example share", None, 15, "2026-01-05").await;
    c.varying_income(&broker, "EXAMPLE SHARE").await;
    c.retype("EXAMPLE SHARE", "DIVIDEND").await;
    let (id, ..) = c.detected().await.pop().unwrap();
    assert_eq!(c.statuses().await, [due("Example share", "CONFIRMED")]);
    assert_eq!(c.linked(id, "EXAMPLE SHARE").await, 3);
}

/// Only the recent dividends are recognised, so the older ones of a first import have no type.
#[tokio::test]
async fn the_older_untyped_dividends_of_a_payee_start_no_series_and_move_none_back() {
    for suggested_before in [false, true] {
        let c = ctx().await;
        let broker = c.account("Broker", AccountType::CompteTitres).await;
        c.varying_income(&broker, "EXAMPLE SHARE").await;
        let last = c
            .tx(&broker, "2026-01-05", "25", "EXAMPLE SHARE", None)
            .await;
        if suggested_before {
            c.detected().await;
        }
        let before = c.get("/api/recurring").await;
        assert_eq!(
            before.as_array().unwrap().len(),
            usize::from(suggested_before)
        );
        picsou::db::query("UPDATE \"transaction\" SET tx_type = 'DIVIDEND' WHERE id = $1")
            .bind(last)
            .execute(&c.app.state.db)
            .await
            .unwrap();
        c.detected().await;
        assert_eq!(c.get("/api/recurring").await, before);
    }
}

/// The edit ends with the next payment, but the amount typed stays.
#[tokio::test]
async fn a_dividend_suggestion_whose_amount_was_typed_stays_after_a_payment() {
    let c = ctx().await;
    let broker = c.account("Broker", AccountType::CompteTitres).await;
    c.varying_income(&broker, "EXAMPLE SHARE").await;
    let (id, label, _) = c.detected().await.pop().unwrap();
    let typed = json!({"label": label, "expectedAmount": 40, "cadence": "MONTHLY", "nextDueDate": "2026-01-05"});
    let r = c.client.put(&format!("/api/recurring/{id}")).json(&typed);
    assert_eq!(r.send().await.status, 200);
    c.tx(&broker, "2026-01-05", "40", "EXAMPLE SHARE", None)
        .await;
    c.detected().await;
    c.retype("EXAMPLE SHARE", "DIVIDEND").await;
    assert_eq!(c.statuses().await, [due("EXAMPLE SHARE", "SUGGESTED")]);
}

/// What else a payer of dividends takes or pays is no dividend: its type or its account tells.
#[tokio::test]
async fn a_dividend_hides_no_fee_interest_or_wage_of_its_payee() {
    for (amount, tx_type, same_account) in [
        ("-5", "NULL", true),
        ("5", "'INTEREST'", true),
        ("2000", "'DEPOSIT'", false),
    ] {
        let c = ctx().await;
        let checking = c.account("Checking", AccountType::Checking).await;
        let broker = c.account("Broker", AccountType::CompteTitres).await;
        for date in ["2025-10-05", "2025-11-05", "2025-12-05"] {
            c.tx(&checking, date, amount, "EXAMPLE BANK", None).await;
        }
        let paid_in = if same_account { &checking } else { &broker };
        c.tx(paid_in, "2025-12-20", "40", "EXAMPLE BANK", None)
            .await;
        picsou::db::query(&format!(
            "UPDATE \"transaction\" SET tx_type = CASE WHEN date = '2025-12-20' \
             THEN 'DIVIDEND' ELSE {tx_type} END"
        ))
        .execute(&c.app.state.db)
        .await
        .unwrap();
        assert_eq!(c.detected().await.len(), 1, "{amount} {tx_type}");

        if tx_type != "'DEPOSIT'" {
            // Followed now, it does not take the dividends in.
            let next = c
                .tx(&checking, "2026-01-05", amount, "EXAMPLE BANK", None)
                .await;
            picsou::db::query(&format!(
                "UPDATE \"transaction\" SET tx_type = {tx_type} WHERE id = $1"
            ))
            .bind(next)
            .execute(&c.app.state.db)
            .await
            .unwrap();
            c.detected().await;
            let series = c.get("/api/recurring").await;
            assert_eq!(series[0]["nextDueDate"], "2026-02-05", "{amount} {tx_type}");
        }
    }
}

/// The fee keeps the dividends of the bank among the payments read.
#[tokio::test]
async fn a_followed_fee_does_not_let_the_dividends_of_its_payee_start_a_series() {
    let c = ctx().await;
    let checking = c.account("Checking", AccountType::Checking).await;
    let dates = ["2025-10-05", "2025-11-05", "2025-12-05"];
    let fee = dates.map(|date| (date, "PRLV SEPA EXAMPLE BANK RUM F900"));
    c.described(&checking, "-5", &fee).await;
    let series = c.detected().await;
    assert_eq!(series.len(), 1);
    let older = dates.map(|date| (date, "VIR SEPA EXAMPLE BANK RUM A100"));
    c.described(&checking, "10", &older).await;
    let last = [("2026-01-05", "VIR SEPA EXAMPLE BANK RUM A100")];
    c.described(&checking, "10", &last).await;
    picsou::db::query("UPDATE \"transaction\" SET tx_type = 'DIVIDEND' WHERE date = '2026-01-05'")
        .execute(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(c.detected().await, series);
}

#[tokio::test]
async fn older_untyped_dividends_are_known_by_their_payee_when_the_reference_changes() {
    let c = ctx().await;
    let broker = c.account("Broker", AccountType::CompteTitres).await;
    let older = "VIR SEPA EXAMPLE SHARE RUM A100";
    let rows = ["2025-10-05", "2025-11-05", "2025-12-05"].map(|date| (date, older));
    c.described(&broker, "10", &rows).await;
    let last = "VIR SEPA EXAMPLE SHARE RUM B200";
    c.described(&broker, "10", &[("2026-01-05", last)]).await;
    picsou::db::query("UPDATE \"transaction\" SET tx_type = 'DIVIDEND' WHERE date = '2026-01-05'")
        .execute(&c.app.state.db)
        .await
        .unwrap();
    assert!(c.detected().await.is_empty());
}

/// The money a broker sends once a year is no bill, even when its other leg is typed a dividend.
#[tokio::test]
async fn a_transfer_whose_other_leg_is_a_dividend_is_not_suggested() {
    for received in [false, true] {
        let c = ctx().await;
        let broker = c.account("Broker", AccountType::CompteTitres).await;
        let checking = c.account("Checking", AccountType::Checking).await;
        for date in ["2024-12-10", "2025-12-10"] {
            c.tx(&broker, date, "-100", "EXAMPLE SENT", None).await;
            if received {
                c.tx(&checking, date, "100", "EXAMPLE RECEIVED", None).await;
            }
        }
        c.retype("EXAMPLE RECEIVED", "DIVIDEND").await;
        let suggested = c.detected().await;
        assert_eq!(suggested.is_empty(), received, "{suggested:?}");
    }
}

/// The amounts became equal, but the last payment says what they are.
#[tokio::test]
async fn a_suggestion_of_untyped_dividends_does_not_confirm_itself() {
    let c = ctx().await;
    let broker = c.account("Broker", AccountType::CompteTitres).await;
    c.varying_income(&broker, "EXAMPLE SHARE").await;
    assert_eq!(c.statuses().await, [due("EXAMPLE SHARE", "SUGGESTED")]);
    picsou::db::query("UPDATE \"transaction\" SET amount = 10")
        .execute(&c.app.state.db)
        .await
        .unwrap();
    let last = c
        .tx(&broker, "2026-01-05", "10", "EXAMPLE SHARE", None)
        .await;
    picsou::db::query("UPDATE \"transaction\" SET tx_type = 'DIVIDEND' WHERE id = $1")
        .bind(last)
        .execute(&c.app.state.db)
        .await
        .unwrap();
    assert_eq!(c.statuses().await, [due("EXAMPLE SHARE", "SUGGESTED")]);
}

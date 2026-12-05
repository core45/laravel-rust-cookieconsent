use laravel::db::AnyTransaction;

pub async fn migrate(tx: &mut AnyTransaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("consent_logs", |table| {
            table.id();
            table.string("consent_id").length(64).index();
            table.string("user_id").nullable().index();
            table.string("action").length(20);
            table.string("accept_type").length(20);
            table.json("accepted_categories");
            table.json("rejected_categories");
            table.json("accepted_services").nullable();
            table.integer("revision").unsigned().default(0);
            table.string("policy_version").nullable();
            table.string("policy_hash").length(64).nullable();
            table.string("language_code").length(12).nullable();
            table.string("ip_address").length(64).nullable();
            table.text("user_agent").nullable();
            table.json("payload");
            table.string("idempotency_key").length(64).nullable().unique();
            table.timestamp("created_at").use_current().index();
        })
        .await
}

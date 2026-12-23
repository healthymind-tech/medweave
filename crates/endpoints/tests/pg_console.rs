//! PostgreSQL `ConsoleStore` integration tests (package P3).
//!
//! Run against an existing PostgreSQL 16 (superuser `postgres`/`postgres`)
//! named by `HFS_TEST_PG_HOST` / `HFS_TEST_PG_PORT` — the HealthyMind CI
//! service container. Without `HFS_TEST_PG_HOST` each test logs and returns.
//! Every test gets a fresh database migrated by the real persistence schema
//! (fork migrations `hm-0008`/`hm-0009` included).

use chrono::Utc;
use helios_endpoints::console::{
    ConsoleAuthMode, ConsoleAuthSettings, ConsoleRole, ConsoleStore, ConsoleStoreError,
    ConsoleUser, OidcIdentity, OidcUser, SystemRole,
};
use helios_endpoints::pg_console::PgConsoleStore;
use helios_persistence::backends::postgres::{PostgresBackend, PostgresConfig};

async fn fresh_pool(prefix: &str) -> Option<deadpool_postgres::Pool> {
    fresh_db(prefix).await.map(|(pool, _)| pool)
}

/// A fresh migrated database: its pool and its configuration (to migrate
/// it again).
async fn fresh_db(prefix: &str) -> Option<(deadpool_postgres::Pool, PostgresConfig)> {
    let Ok(host) = std::env::var("HFS_TEST_PG_HOST") else {
        eprintln!("HFS_TEST_PG_HOST unset; skipping {prefix}");
        return None;
    };
    let port: u16 = std::env::var("HFS_TEST_PG_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(5432);
    let dbname = format!("{prefix}_{}", uuid::Uuid::new_v4().simple());
    let (admin, conn) = tokio_postgres::Config::new()
        .host(&host)
        .port(port)
        .user("postgres")
        .password("postgres")
        .dbname("postgres")
        .connect(tokio_postgres::NoTls)
        .await
        .expect("connect to the test server");
    tokio::spawn(conn);
    admin
        .batch_execute(&format!("CREATE DATABASE {dbname}"))
        .await
        .expect("create database");
    let config = PostgresConfig {
        host,
        port,
        dbname,
        user: "postgres".into(),
        password: Some("postgres".into()),
        max_connections: 4,
        ..Default::default()
    };
    let backend = PostgresBackend::new(config.clone()).await.expect("backend");
    backend.init_schema().await.expect("migrations");
    Some((backend.shared_pool(), config))
}

fn user(name: &str, role: SystemRole) -> ConsoleUser {
    ConsoleUser {
        id: String::new(),
        username: name.into(),
        display_name: Some(format!("{name} display")),
        email: None,
        role,
        disabled: false,
        must_change_password: true,
        password_hash: Some("$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaA".into()),
        revision: 0,
        created_at: Utc::now(),
        updated_at: Utc::now(),
        last_login_at: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_integration_console_store_settings_cas() {
    let Some(pool) = fresh_pool("p3_settings").await else {
        return;
    };
    let store = PgConsoleStore::new(pool);
    assert!(store.settings().await.unwrap().is_none());
    let mut s = ConsoleAuthSettings {
        mode: ConsoleAuthMode::Local,
        ..Default::default()
    };
    let r1 = store.save_settings(&s, 0, "admin").await.unwrap();
    assert_eq!(r1, 1);
    // A second "first save" conflicts.
    assert_eq!(
        store.save_settings(&s, 0, "admin").await,
        Err(ConsoleStoreError::Conflict { current: 1 })
    );
    s.session_idle_minutes = 30;
    let r2 = store.save_settings(&s, r1, "admin").await.unwrap();
    assert_eq!(r2, 2);
    assert_eq!(
        store.save_settings(&s, r1, "admin").await,
        Err(ConsoleStoreError::Conflict { current: 2 })
    );
    let (loaded, rev) = store.settings().await.unwrap().unwrap();
    assert_eq!(rev, 2);
    assert_eq!(loaded, s);
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_integration_console_store_users_and_last_admin() {
    let Some(pool) = fresh_pool("p3_users").await else {
        return;
    };
    let store = PgConsoleStore::new(pool.clone());
    let alice = store
        .create_user(user("Alice", SystemRole::SystemAdmin))
        .await
        .unwrap();
    assert!(!alice.id.is_empty());
    assert_eq!(alice.revision, 1);
    assert_eq!(
        store.create_user(user("alice", SystemRole::Auditor)).await,
        Err(ConsoleStoreError::DuplicateUsername("alice".into()))
    );
    assert_eq!(
        store.user_by_name("ALICE").await.unwrap().unwrap().id,
        alice.id
    );
    assert_eq!(
        store.user_by_id(&alice.id).await.unwrap().unwrap().username,
        "Alice"
    );

    // Last enabled admin: cannot demote, disable or delete.
    let mut demoted = alice.clone();
    demoted.role = SystemRole::Auditor;
    demoted.password_hash = None;
    assert!(matches!(
        store.update_user(demoted.clone(), 1).await,
        Err(ConsoleStoreError::Forbidden(_))
    ));
    let mut disabled = alice.clone();
    disabled.disabled = true;
    assert!(matches!(
        store.update_user(disabled, 1).await,
        Err(ConsoleStoreError::Forbidden(_))
    ));
    assert!(matches!(
        store.delete_user(&alice.id).await,
        Err(ConsoleStoreError::Forbidden(_))
    ));

    // With a second admin, demotion works; revision CAS is enforced; a
    // `None` hash keeps the stored one.
    let bob = store
        .create_user(user("bob", SystemRole::SystemAdmin))
        .await
        .unwrap();
    let updated = store.update_user(demoted.clone(), 1).await.unwrap();
    assert_eq!(updated.role, SystemRole::Auditor);
    assert_eq!(updated.revision, 2);
    assert!(updated.password_hash.is_some());
    assert_eq!(
        store.update_user(demoted, 1).await,
        Err(ConsoleStoreError::Conflict { current: 2 })
    );
    // Now bob is the last admin.
    assert!(matches!(
        store.delete_user(&bob.id).await,
        Err(ConsoleStoreError::Forbidden(_))
    ));
    store.delete_user(&alice.id).await.unwrap();
    assert_eq!(
        store.delete_user(&alice.id).await,
        Err(ConsoleStoreError::NotFound)
    );

    store.record_login(&bob.id, Utc::now()).await.unwrap();
    let bob2 = store.user_by_id(&bob.id).await.unwrap().unwrap();
    assert!(bob2.last_login_at.is_some());
    assert_eq!(bob2.revision, 1, "sign-in is not an edit");
    assert_eq!(store.list_users().await.unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_integration_console_store_role_bindings() {
    let Some(pool) = fresh_pool("p3_bindings").await else {
        return;
    };
    {
        let client = pool.get().await.unwrap();
        client
            .execute(
                "INSERT INTO hfs_endpoints (id, name, path, tenant_id, status, managed_by, spec)
                 VALUES ('e1', 'lab', 'lab', 'lab', 'enabled', 'ui', '{}'::jsonb)",
                &[],
            )
            .await
            .expect("insert endpoint");
    }
    let store = PgConsoleStore::new(pool.clone());
    store
        .set_role_binding("local:bob", "lab", ConsoleRole::Editor, "admin")
        .await
        .unwrap();
    assert_eq!(
        store
            .set_role_binding("local:bob", "nope", ConsoleRole::Editor, "admin")
            .await,
        Err(ConsoleStoreError::NotFound)
    );
    let roles = store.endpoint_roles("local:bob").await.unwrap();
    assert_eq!(roles.get("lab"), Some(&ConsoleRole::Editor));
    store
        .set_role_binding("local:bob", "lab", ConsoleRole::Admin, "admin")
        .await
        .unwrap();
    let all = store.list_role_bindings().await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].role, ConsoleRole::Admin);
    store.delete_role_binding("local:bob", "lab").await.unwrap();
    assert_eq!(
        store.delete_role_binding("local:bob", "lab").await,
        Err(ConsoleStoreError::NotFound)
    );
    assert!(store.endpoint_roles("local:bob").await.unwrap().is_empty());
}

/// `hm-0070-console-system-roles` on a database written before system
/// roles: admin → system-admin, viewer and editor → auditor (no global
/// edit survives), revisions bumped, bindings kept, endpoint codes
/// backfilled from the name and kept unique, old values refused after.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_integration_console_system_roles_upgrade() {
    let Some((pool, config)) = fresh_db("hm0070_upgrade").await else {
        return;
    };
    {
        let client = pool.get().await.unwrap();
        // Back to the state before hm-0070: the old CHECK, the old values,
        // endpoints without a code, the migration not recorded.
        client
            .batch_execute(
                "DROP INDEX IF EXISTS uq_hfs_endpoints_code;
                 ALTER TABLE hfs_console_users DROP CONSTRAINT hfs_console_users_role_check;
                 ALTER TABLE hfs_console_users ADD CONSTRAINT hfs_console_users_role_check
                     CHECK (role IN ('viewer','editor','admin'));
                 DELETE FROM hm_schema_migrations WHERE name = 'hm-0070-console-system-roles';
                 INSERT INTO hfs_console_users (id, username, role, disabled, must_change_password, revision)
                 VALUES ('u1','ada','admin',false,false,3),
                        ('u2','vera','viewer',false,false,1),
                        ('u3','eddie','editor',false,false,7);
                 INSERT INTO hfs_endpoints (id, name, path, tenant_id, status, managed_by, spec)
                 VALUES ('e1','lab','lab','lab','enabled','ui','{}'::jsonb),
                        ('e2','old','old','old','deleted','ui','{}'::jsonb),
                        ('e3','ward','ward','ward','enabled','ui','{\"code\":\"ward-7\"}'::jsonb);
                 INSERT INTO hfs_console_settings (id, settings, revision)
                 VALUES (1, '{\"mode\":\"oidc\",\"oidc\":{\"issuer\":\"https://idp.example\",
                     \"clientId\":\"hfs-web\",\"roleMapping\":{\"admin\":[\"a\"],
                     \"editor\":[\"e\"],\"viewer\":[\"v\"]},\"defaultRole\":\"admin\"}}'::jsonb, 1)
                 ON CONFLICT (id) DO UPDATE SET settings = EXCLUDED.settings;",
            )
            .await
            .expect("legacy rows");
    }
    let store = PgConsoleStore::new(pool.clone());
    store
        .set_role_binding("local:eddie", "lab", ConsoleRole::Editor, "t")
        .await
        .unwrap();
    // A former global admin limited to viewer on `lab` by a binding (it
    // stays system-admin: listed for review), and an OIDC subject bound
    // below admin (possible case).
    store
        .set_role_binding("local:ada", "lab", ConsoleRole::Viewer, "t")
        .await
        .unwrap();
    store
        .set_role_binding(
            "oidc:https://idp.example#u-9",
            "ward",
            ConsoleRole::Editor,
            "t",
        )
        .await
        .unwrap();
    // Unknown stored values fail closed (the store refuses to read them).
    assert!(store.user_by_name("ada").await.is_err());

    // Start again: only hm-0070 is pending.
    PostgresBackend::new(config)
        .await
        .expect("backend")
        .init_schema()
        .await
        .expect("hm-0070");

    let role = |name: &'static str| {
        let store = &store;
        async move { store.user_by_name(name).await.unwrap().unwrap() }
    };
    let ada = role("ada").await;
    assert_eq!((ada.role, ada.revision), (SystemRole::SystemAdmin, 4));
    let vera = role("vera").await;
    assert_eq!((vera.role, vera.revision), (SystemRole::Auditor, 2));
    let eddie = role("eddie").await;
    assert_eq!(
        (eddie.role, eddie.revision),
        (SystemRole::Auditor, 8),
        "the global editor is read-only now"
    );
    assert_eq!(
        store
            .endpoint_roles("local:eddie")
            .await
            .unwrap()
            .get("lab"),
        Some(&ConsoleRole::Editor),
        "bindings are kept"
    );

    let client = pool.get().await.unwrap();
    let note: Option<String> = client
        .query_one(
            "SELECT note FROM hm_schema_migrations WHERE name = 'hm-0070-console-system-roles'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    let note = note.unwrap();
    assert!(note.contains("eddie"), "downgraded accounts listed: {note}");
    assert!(
        note.contains("REVIEW former admins") && note.contains("local:ada (viewer on lab)"),
        "an admin whose binding lowered its role is listed: {note}"
    );
    assert!(
        note.contains("REVIEW OIDC subjects") && note.contains("u-9 (editor on ward)"),
        "OIDC subjects bound below admin are listed: {note}"
    );
    assert_eq!(
        role("ada").await.role,
        SystemRole::SystemAdmin,
        "kept as system-admin (no silent demotion)"
    );
    // The settings JSON is not rewritten; it reads without escalation: the
    // mapping keeps its keys, a legacy `admin` default refuses.
    let raw: serde_json::Value = client
        .query_one(
            "SELECT settings FROM hfs_console_settings WHERE id = 1",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(raw["oidc"]["defaultRole"], "admin", "stored JSON untouched");
    let (settings, _) = store.settings().await.unwrap().unwrap();
    let oidc = settings.oidc.unwrap();
    assert_eq!(oidc.default_role, None, "legacy admin default refuses");
    assert_eq!(
        oidc.role_mapping.resolve(&["e".into()], oidc.default_role),
        Some(SystemRole::Auditor),
        "a legacy editor claim maps to auditor"
    );
    assert_eq!(
        oidc.role_mapping.resolve(&["a".into()], oidc.default_role),
        Some(SystemRole::SystemAdmin)
    );
    assert_eq!(
        oidc.role_mapping.resolve(&["x".into()], oidc.default_role),
        None
    );
    let codes: Vec<(String, Option<String>)> = client
        .query(
            "SELECT name, spec->>'code' FROM hfs_endpoints ORDER BY name",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    assert_eq!(
        codes,
        vec![
            ("lab".into(), Some("lab".into())),
            ("old".into(), None),
            ("ward".into(), Some("ward-7".into())),
        ]
    );
    // The old values can no longer be stored; codes stay unique.
    assert!(
        client
            .execute(
                "UPDATE hfs_console_users SET role = 'editor' WHERE id = 'u2'",
                &[]
            )
            .await
            .is_err()
    );
    assert!(
        client
            .execute(
                "INSERT INTO hfs_endpoints (id, name, path, tenant_id, status, managed_by, spec)
                 VALUES ('e4','lab2','lab2','lab2','enabled','ui','{\"code\":\"lab\"}'::jsonb)",
                &[],
            )
            .await
            .is_err()
    );
}

/// A database migrated by an earlier, unreleased hm-0070 kept a partial
/// `uq_hfs_endpoints_code` (live rows only). Startup rebuilds it over deleted
/// rows too, unless deleted rows already share a code (then it stays partial
/// and the start still succeeds).
#[tokio::test(flavor = "multi_thread")]
async fn postgres_integration_partial_code_index_is_rebuilt() {
    let Some((pool, config)) = fresh_db("hm0070_index").await else {
        return;
    };
    let client = pool.get().await.unwrap();
    let partial = || async {
        client
            .query_one(
                "SELECT i.indpred IS NOT NULL FROM pg_index i
                   JOIN pg_class c ON c.oid = i.indexrelid
                  WHERE c.relname = 'uq_hfs_endpoints_code'",
                &[],
            )
            .await
            .unwrap()
            .get::<_, bool>(0)
    };
    assert!(!partial().await, "a fresh database gets the full index");
    client
        .batch_execute(
            "DROP INDEX uq_hfs_endpoints_code;
             CREATE UNIQUE INDEX uq_hfs_endpoints_code ON hfs_endpoints ((spec->>'code'))
                 WHERE status <> 'deleted';
             INSERT INTO hfs_endpoints (id, name, path, tenant_id, status, managed_by, spec)
             VALUES ('e1','lab','lab','lab','enabled','ui','{\"code\":\"lab\"}'::jsonb),
                    ('e0','lab','lab','lab','deleted','ui','{\"code\":\"lab\"}'::jsonb);",
        )
        .await
        .unwrap();
    let restart = || async {
        PostgresBackend::new(config.clone())
            .await
            .expect("backend")
            .init_schema()
            .await
            .expect("start")
    };
    restart().await;
    assert!(partial().await, "a shared code keeps the partial index");
    client
        .batch_execute("DELETE FROM hfs_endpoints WHERE id = 'e0'")
        .await
        .unwrap();
    restart().await;
    assert!(!partial().await, "rebuilt over deleted rows");
}

/// The OIDC user directory on PostgreSQL passes the same conformance as the
/// memory store (`helios-admin-auth`'s `oidc_directory_conformance`),
/// terminology-scope bindings (hm-0012) of a pending entry included.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_integration_console_oidc_directory() {
    let Some(pool) = fresh_pool("hm0071_directory").await else {
        return;
    };
    {
        let client = pool.get().await.unwrap();
        client
            .batch_execute(
                "INSERT INTO hfs_endpoints (id, name, path, tenant_id, status, managed_by, spec)
                 VALUES ('e1', 'lab', 'lab', 'lab', 'enabled', 'ui', '{}'::jsonb);",
            )
            .await
            .expect("insert endpoint");
    }
    let store = PgConsoleStore::new(pool.clone());
    helios_endpoints::console::conformance::oidc_directory(&store, "lab").await;

    // Concurrent pre-provisioning of one e-mail (separate connections):
    // the duplicate check runs under the advisory lock, so exactly one
    // pending entry is created.
    let mut tasks = Vec::new();
    for i in 0..8 {
        let store = PgConsoleStore::new(pool.clone());
        tasks.push(tokio::spawn(async move {
            let now = Utc::now();
            store
                .create_pending_oidc_user(OidcUser {
                    id: String::new(),
                    issuer: None,
                    sub: None,
                    email: Some(
                        if i % 2 == 0 {
                            "race@example.org"
                        } else {
                            "RACE@example.org"
                        }
                        .into(),
                    ),
                    email_verified: false,
                    display_name: None,
                    role: Some(SystemRole::User),
                    disabled: false,
                    pending_expires_at: Some(now + chrono::Duration::days(1)),
                    first_login_at: None,
                    last_login_at: None,
                    created_by: None,
                    revision: 0,
                    created_at: now,
                    updated_at: now,
                })
                .await
        }));
    }
    let mut created = 0;
    for t in tasks {
        match t.await.unwrap() {
            Ok(_) => created += 1,
            Err(ConsoleStoreError::DuplicateEmail(_)) => {}
            Err(e) => panic!("{e}"),
        }
    }
    assert_eq!(created, 1, "one pending entry per e-mail");
    assert_eq!(
        store
            .oidc_users_by_email("race@example.org")
            .await
            .unwrap()
            .len(),
        1
    );

    // A pending entry's terminology-scope binding moves with its endpoint
    // bindings when the hm-0012 table exists.
    let client = pool.get().await.unwrap();
    client
        .batch_execute(helios_persistence::backends::postgres::HM_0012_SQL)
        .await
        .expect("hm-0012");
    let now = Utc::now();
    let p = store
        .create_pending_oidc_user(OidcUser {
            id: String::new(),
            issuer: None,
            sub: None,
            email: Some("tess@example.org".into()),
            email_verified: false,
            display_name: None,
            role: Some(SystemRole::User),
            disabled: false,
            pending_expires_at: Some(now + chrono::Duration::days(1)),
            first_login_at: None,
            last_login_at: None,
            created_by: None,
            revision: 0,
            created_at: now,
            updated_at: now,
        })
        .await
        .unwrap();
    client
        .execute(
            "INSERT INTO hfs_console_scope_bindings (subject, scope, role) \
             VALUES ($1, 'terminology', 'editor')",
            &[&p.subject()],
        )
        .await
        .unwrap();
    let identity = OidcIdentity {
        issuer: "https://idp.example".into(),
        sub: "t-1".into(),
        email: Some("tess@example.org".into()),
        email_verified: true,
        display_name: None,
    };
    let linked = store
        .link_pending_oidc_user(&p.id, &identity, now)
        .await
        .unwrap()
        .expect("linked");
    let scoped: Vec<String> = client
        .query("SELECT subject FROM hfs_console_scope_bindings", &[])
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert_eq!(scoped, vec![linked.subject()]);
    store.delete_oidc_user(&linked.id).await.unwrap();
    let left: i64 = client
        .query_one("SELECT COUNT(*) FROM hfs_console_scope_bindings", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0, "a deleted user's scope bindings go too");
}

/// `hm-0071-console-oidc-directory` on a database written before it: the
/// directory table appears, existing bindings become `manual` and keep
/// working, the primary key includes the source, and the migration is
/// idempotent.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_integration_console_oidc_directory_upgrade() {
    let Some((pool, config)) = fresh_db("hm0071_upgrade").await else {
        return;
    };
    {
        let client = pool.get().await.unwrap();
        // Back to the state before hm-0071.
        client
            .batch_execute(
                "DROP TABLE hfs_console_oidc_users;
                 ALTER TABLE hfs_console_role_bindings DROP COLUMN source;
                 ALTER TABLE hfs_console_role_bindings ADD PRIMARY KEY (subject, endpoint_id);
                 DELETE FROM hm_schema_migrations WHERE name = 'hm-0071-console-oidc-directory';
                 INSERT INTO hfs_endpoints (id, name, path, tenant_id, status, managed_by, spec)
                 VALUES ('e1','lab','lab','lab','enabled','ui','{}'::jsonb);
                 INSERT INTO hfs_console_role_bindings (subject, endpoint_id, role, created_by)
                 VALUES ('local:bob', 'e1', 'editor', 't'),
                        ('oidc:https://idp.example|u-1', 'e1', 'viewer', 't');",
            )
            .await
            .expect("legacy state");
    }
    for _ in 0..2 {
        PostgresBackend::new(config.clone())
            .await
            .expect("backend")
            .init_schema()
            .await
            .expect("hm-0071");
    }
    // Idempotent on its own too.
    pool.get()
        .await
        .unwrap()
        .batch_execute(helios_persistence::backends::postgres::FORK_CONSOLE_OIDC_DIRECTORY_SQL)
        .await
        .expect("re-run");
    let client = pool.get().await.unwrap();
    let sources: Vec<(String, String)> = client
        .query(
            "SELECT subject, source FROM hfs_console_role_bindings ORDER BY subject",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect();
    assert_eq!(
        sources,
        vec![
            ("local:bob".to_string(), "manual".to_string()),
            (
                "oidc:https://idp.example|u-1".to_string(),
                "manual".to_string()
            ),
        ]
    );
    let pk: String = client
        .query_one(
            "SELECT pg_get_constraintdef(oid) FROM pg_constraint
              WHERE conrelid = to_regclass(format('%I.%I', current_schema(), 'hfs_console_role_bindings'))
                AND contype = 'p'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(pk, "PRIMARY KEY (subject, endpoint_id, source)");
    let store = PgConsoleStore::new(pool.clone());
    assert_eq!(
        store.endpoint_roles("local:bob").await.unwrap().get("lab"),
        Some(&ConsoleRole::Editor)
    );
    store
        .set_role_binding("local:bob", "lab", ConsoleRole::Admin, "t")
        .await
        .expect("upsert on the new key");
    assert_eq!(
        store.endpoint_roles("local:bob").await.unwrap().get("lab"),
        Some(&ConsoleRole::Admin)
    );
    // A binding of another source on the same pair is a separate row
    // (phase 3) and is not what the manual API reads or removes.
    client
        .execute(
            "INSERT INTO hfs_console_role_bindings (subject, endpoint_id, role, source)
             VALUES ('local:bob', 'e1', 'viewer', 'claim')",
            &[],
        )
        .await
        .expect("a second source");
    assert_eq!(store.list_role_bindings().await.unwrap().len(), 2);
    store.delete_role_binding("local:bob", "lab").await.unwrap();
    assert!(store.endpoint_roles("local:bob").await.unwrap().is_empty());
    // The directory works on the upgraded database; its constraints hold.
    assert!(store.list_oidc_users().await.unwrap().is_empty());
    assert!(
        client
            .execute(
                "INSERT INTO hfs_console_oidc_users (id, issuer) VALUES ('x', 'https://i')",
                &[],
            )
            .await
            .is_err(),
        "issuer without sub"
    );
    assert!(
        client
            .execute("INSERT INTO hfs_console_oidc_users (id) VALUES ('y')", &[])
            .await
            .is_err(),
        "a pending entry needs an e-mail and an expiry"
    );
    assert!(
        client
            .execute(
                "INSERT INTO hfs_console_oidc_users (id, issuer, sub, role)
                 VALUES ('z', 'https://i', 's', 'admin')",
                &[],
            )
            .await
            .is_err(),
        "legacy role names are refused"
    );
}

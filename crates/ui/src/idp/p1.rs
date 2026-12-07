//! IdP P1 console pages and sections (Keycloak replacement for people):
//!
//! * `/ui/idp/{realm}/roles` — realm roles (with composites), groups (tree,
//!   role mappings) and claim mappers, plus the Keycloak-compatible mapper
//!   preset;
//! * client page — client roles, back-/front-channel logout URIs, "require
//!   a second factor";
//! * user page — realm roles, client roles, groups, attributes; second
//!   factors with "reset" and "sign out everywhere";
//! * settings — MFA policy and TOTP, lockout backoff, account & e-mail
//!   (reset, verification, sign-up, profile editing, sign-in with e-mail,
//!   realm SMTP with a write-only password);
//! * sessions — the back-channel logout outbox.
//!
//! Every write goes through the admin service and the realm/client
//! validation; nothing changes behaviour until an administrator saves it.

use std::collections::BTreeMap;

use askama::Template;
use axum::Extension;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use helios_endpoints::{ConsolePrincipal, SecretInput};
use helios_idp::authz::{ClaimMapper, MapperKind};
use helios_idp::client::ClientSpec;
use helios_idp::realm::{
    GroupDef, MfaPolicy, OtpAlgorithm, RealmSpec, RoleDef, SmtpEncryption, SmtpSettings,
};
use helios_idp::store::RealmRecord;
use helios_idp::user::{RealmUser, UserKind};
use helios_idp_admin::service::{IdpConsole, OpError};
use serde::Deserialize;

use super::manage::{RealmHead, head};
use super::{Errors, console, flash_key, see_other, values};
use crate::i18n::{I18n, RequestLocale};
use crate::manager::forms::Form;
use crate::{RequestTenant, RequestVersion, WebState, current_status, render};

macro_rules! ctx {
    ($c:ident, $realm:expr) => {{
        let $c = match console() {
            Ok(c) => c,
            Err(r) => return r,
        };
        match $c.realm(&$realm).await {
            Ok(rec) => ($c, rec),
            Err(e) => return (super::op_status(&e), e.message).into_response(),
        }
    }};
}

fn split_list(s: &str) -> Vec<String> {
    s.split([',', '\n'])
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(String::from)
        .collect()
}

// ------------------------------------------------------------ roles page

pub(crate) struct RoleRow {
    /// URL-encoded name (edit link).
    pub edit: String,
    pub name: String,
    pub description: String,
    pub composites: String,
}

pub(crate) struct GroupRow {
    pub edit: String,
    pub name: String,
    pub path: String,
    pub realm_roles: String,
    pub client_roles: String,
}

pub(crate) struct MapperRow {
    pub name: String,
    pub claim: String,
    pub kind_key: &'static str,
    pub detail: String,
    pub targets: String,
}

/// A checkbox choice.
pub(crate) struct Choice {
    pub value: String,
    pub label: String,
    pub checked: bool,
}

#[derive(Template)]
#[template(path = "pages/idp/roles.html")]
pub(crate) struct RolesPage {
    pub status: crate::Status,
    pub i18n: I18n,
    pub active_page: &'static str,
    pub head: RealmHead,
    pub revision: i64,
    pub roles: Vec<RoleRow>,
    pub groups: Vec<GroupRow>,
    pub mappers: Vec<MapperRow>,
    /// Role form (add or edit).
    pub role_form: BTreeMap<String, String>,
    pub role_editing: bool,
    pub group_form: BTreeMap<String, String>,
    pub group_editing: bool,
    pub group_parents: Vec<Choice>,
    pub group_roles: Vec<Choice>,
    pub mapper_form: BTreeMap<String, String>,
    pub errors: Errors,
    pub flash: Option<String>,
}

impl RolesPage {
    pub fn parent_opts(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        use helios_ui_chrome::ds::Opt;
        std::iter::once(Opt::new("", self.i18n.t("idpc-group-top")))
            .chain(
                self.group_parents
                    .iter()
                    .map(|p| Opt::new(p.value.clone(), p.label.clone()).selected(p.checked)),
            )
            .collect()
    }
    pub fn mapper_kind_opts(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        super::opts(
            &self.i18n,
            &[
                ("realm-roles", "idpc-mapper-kind-realm-roles"),
                ("client-roles", "idpc-mapper-kind-client-roles"),
                ("groups", "idpc-mapper-kind-groups"),
                ("user-attribute", "idpc-mapper-kind-user-attribute"),
                ("hardcoded", "idpc-mapper-kind-hardcoded"),
                ("user-property", "idpc-mapper-kind-user-property"),
            ],
            self.mv("mapper_kind"),
        )
    }
    pub fn mapper_property_opts(&self) -> Vec<helios_ui_chrome::ds::Opt> {
        use helios_ui_chrome::ds::Opt;
        ["username", "email", "kind", "id"]
            .iter()
            .map(|p| Opt::new(*p, *p).selected(self.mis("mapper_property", p)))
            .collect()
    }
    pub fn rv(&self, k: &str) -> &str {
        self.role_form.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn gv(&self, k: &str) -> &str {
        self.group_form.get(k).map(String::as_str).unwrap_or("")
    }
    pub fn mv(&self, k: &str) -> &str {
        self.mapper_form.get(k).map(String::as_str).unwrap_or("")
    }
    /// Whether the mapper form's `k` is `v` (select options).
    pub fn mis(&self, k: &str, v: &str) -> bool {
        self.mv(k) == v
    }
    pub fn err(&self, k: &str) -> String {
        self.errors.get(k)
    }
    pub fn role_title(&self) -> String {
        self.i18n.t(if self.role_editing {
            "idpc-role-edit"
        } else {
            "idpc-role-add"
        })
    }
    pub fn group_title(&self) -> String {
        self.i18n.t(if self.group_editing {
            "idpc-group-edit"
        } else {
            "idpc-group-add"
        })
    }
}

/// A pending edit of the realm spec (one per form kind).
type SpecEdit = Box<dyn FnOnce(&mut RealmSpec) -> Result<(), OpError> + Send>;

fn enc(s: &str) -> String {
    form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[derive(Deserialize, Default)]
pub(crate) struct RolesQuery {
    done: Option<String>,
    edit_role: Option<String>,
    edit_group: Option<String>,
}

fn mapper_kind_key(k: &MapperKind) -> &'static str {
    match k {
        MapperKind::RealmRoles { .. } => "idpc-mapper-kind-realm-roles",
        MapperKind::ClientRoles { .. } => "idpc-mapper-kind-client-roles",
        MapperKind::Groups { .. } => "idpc-mapper-kind-groups",
        MapperKind::UserAttribute { .. } => "idpc-mapper-kind-user-attribute",
        MapperKind::Hardcoded { .. } => "idpc-mapper-kind-hardcoded",
        MapperKind::UserProperty { .. } => "idpc-mapper-kind-user-property",
    }
}

fn mapper_detail(k: &MapperKind) -> String {
    match k {
        MapperKind::RealmRoles { prefix } => prefix.clone().unwrap_or_default(),
        MapperKind::ClientRoles { client_id, prefix } => [
            client_id.clone().unwrap_or_default(),
            prefix.clone().unwrap_or_default(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · "),
        MapperKind::Groups { full_path } => {
            if *full_path {
                "/path".into()
            } else {
                String::new()
            }
        }
        MapperKind::UserAttribute {
            attribute,
            multivalued,
        } => {
            if *multivalued {
                format!("{attribute} []")
            } else {
                attribute.clone()
            }
        }
        MapperKind::Hardcoded { value } => value.to_string(),
        MapperKind::UserProperty { property } => property.clone(),
    }
}

async fn client_roles_of(c: &IdpConsole, rec: &RealmRecord) -> Vec<(String, Vec<RoleDef>)> {
    c.admin
        .list_clients(&rec.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| !r.spec.roles.is_empty())
        .map(|r| (r.spec.client_id, r.spec.roles))
        .collect()
}

#[allow(clippy::too_many_arguments)]
async fn roles_render(
    st: &WebState,
    locale: RequestLocale,
    rv: &RequestVersion,
    rt: &RequestTenant,
    c: &IdpConsole,
    rec: &RealmRecord,
    errors: Errors,
    flash: Option<String>,
    role_form: Option<BTreeMap<String, String>>,
    group_form: Option<BTreeMap<String, String>>,
    mapper_form: Option<BTreeMap<String, String>>,
    q: &RolesQuery,
) -> Response {
    let s = &rec.spec;
    let i18n = I18n::new(locale);
    let roles = s
        .roles
        .iter()
        .map(|r| RoleRow {
            edit: enc(&r.name),
            name: r.name.clone(),
            description: r.description.clone().unwrap_or_default(),
            composites: r.composites.join(", "),
        })
        .collect();
    let groups = s
        .groups
        .iter()
        .map(|g| GroupRow {
            edit: enc(&g.name),
            name: g.name.clone(),
            path: s.group_path(&g.name),
            realm_roles: g.realm_roles.join(", "),
            client_roles: g.client_roles.join(", "),
        })
        .collect();
    let mappers = s
        .claim_mappers
        .iter()
        .map(|m| {
            let mut t = vec![];
            if m.access_token {
                t.push(i18n.t("idpc-mapper-at"));
            }
            if m.id_token {
                t.push(i18n.t("idpc-mapper-id"));
            }
            if m.userinfo {
                t.push(i18n.t("idpc-mapper-userinfo"));
            }
            MapperRow {
                name: m.name.clone(),
                claim: m.claim.clone(),
                kind_key: mapper_kind_key(&m.kind),
                detail: mapper_detail(&m.kind),
                targets: t.join(", "),
            }
        })
        .collect();
    // Role form: posted values, the role being edited, or empty.
    let mut role_editing = false;
    let role_form = role_form.unwrap_or_else(|| {
        let mut m = BTreeMap::new();
        if let Some(r) = q.edit_role.as_deref().and_then(|n| s.role(n)) {
            role_editing = true;
            m.insert("role_original".into(), r.name.clone());
            m.insert("role_name".into(), r.name.clone());
            m.insert(
                "role_description".into(),
                r.description.clone().unwrap_or_default(),
            );
            m.insert("role_composites".into(), r.composites.join(", "));
        }
        m
    });
    if role_form.contains_key("role_original") && !role_form["role_original"].is_empty() {
        role_editing = true;
    }
    let mut group_form = group_form.unwrap_or_else(|| {
        let mut m = BTreeMap::new();
        if let Some(g) = q.edit_group.as_deref().and_then(|n| s.group(n)) {
            m.insert("group_original".into(), g.name.clone());
            m.insert("group_name".into(), g.name.clone());
            m.insert("group_parent".into(), g.parent.clone().unwrap_or_default());
            m.insert(
                "group_description".into(),
                g.description.clone().unwrap_or_default(),
            );
            m.insert("group_client_roles".into(), g.client_roles.join(", "));
            m.insert("group_realm_roles".into(), g.realm_roles.join(","));
        }
        m
    });
    let group_editing = group_form
        .get("group_original")
        .is_some_and(|o| !o.is_empty());
    let selected_roles = split_list(
        group_form
            .get("group_realm_roles")
            .map(String::as_str)
            .unwrap_or(""),
    );
    let editing_name = group_form
        .get("group_original")
        .cloned()
        .unwrap_or_default();
    let group_parents = s
        .groups
        .iter()
        .filter(|g| g.name != editing_name)
        .map(|g| Choice {
            value: g.name.clone(),
            label: s.group_path(&g.name),
            checked: group_form.get("group_parent") == Some(&g.name),
        })
        .collect();
    let group_roles = s
        .roles
        .iter()
        .map(|r| Choice {
            value: r.name.clone(),
            label: r.name.clone(),
            checked: selected_roles.contains(&r.name),
        })
        .collect();
    group_form.remove("group_realm_roles");
    let mapper_form = mapper_form.unwrap_or_else(|| {
        let mut m = BTreeMap::new();
        m.insert("mapper_kind".into(), "realm-roles".into());
        m.insert("mapper_at".into(), "on".into());
        m.insert("mapper_id".into(), "on".into());
        m.insert("mapper_userinfo".into(), "on".into());
        m
    });
    let failed = !errors.is_empty();
    let mut r = render(RolesPage {
        status: current_status(st, rv.0, rt),
        i18n,
        active_page: "idp-realms",
        head: head(c, rec, "roles"),
        revision: rec.revision,
        roles,
        groups,
        mappers,
        role_form,
        role_editing,
        group_form,
        group_editing,
        group_parents,
        group_roles,
        mapper_form,
        errors,
        flash,
    });
    if failed {
        *r.status_mut() = StatusCode::UNPROCESSABLE_ENTITY;
    }
    r
}

pub(crate) async fn roles_page(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    Query(q): Query<RolesQuery>,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    roles_render(
        &st,
        locale,
        &rv,
        &rt,
        &c,
        &rec,
        Errors::default(),
        flash_key(q.done.as_deref()),
        None,
        None,
        None,
        &q,
    )
    .await
}

/// Maps a realm validation field onto the roles page's inputs.
fn roles_error_field(f: &str, kind: &str) -> String {
    let leaf = f.rsplit('.').next().unwrap_or(f);
    match (kind, leaf) {
        ("role", "composites") => "role_composites".into(),
        ("role", _) if f.starts_with("roles") => "role_name".into(),
        ("group", "parent") => "group_parent".into(),
        ("group", "realmRoles") => "group_realm_roles".into(),
        ("group", "clientRoles") => "group_client_roles".into(),
        ("group", _) if f.starts_with("groups") => "group_name".into(),
        ("mapper", "claim") => "mapper_claim".into(),
        ("mapper", "attribute") => "mapper_attribute".into(),
        ("mapper", "property") => "mapper_property".into(),
        ("mapper", _) if f.starts_with("claimMappers") => "mapper_name".into(),
        _ => f.to_string(),
    }
}

fn form_map(body: &[u8]) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    for (k, v) in form_urlencoded::parse(body) {
        let e = m.entry(k.into_owned()).or_insert_with(String::new);
        if !e.is_empty() {
            e.push(',');
        }
        e.push_str(&v);
    }
    m
}

/// A mapper from the add form.
fn mapper_from(f: &Form) -> Result<ClaimMapper, OpError> {
    let opt = |k: &str| f.opt(k);
    let kind = match f.get("mapper_kind") {
        "realm-roles" => MapperKind::RealmRoles {
            prefix: opt("mapper_prefix"),
        },
        "client-roles" => MapperKind::ClientRoles {
            client_id: opt("mapper_client"),
            prefix: opt("mapper_prefix"),
        },
        "groups" => MapperKind::Groups {
            full_path: f.checked("mapper_full_path"),
        },
        "user-attribute" => MapperKind::UserAttribute {
            attribute: f.get("mapper_attribute").to_string(),
            multivalued: f.checked("mapper_multivalued"),
        },
        "hardcoded" => {
            let raw = f.get("mapper_value");
            let value = serde_json::from_str(raw)
                .unwrap_or_else(|_| serde_json::Value::String(raw.to_string()));
            MapperKind::Hardcoded { value }
        }
        "user-property" => MapperKind::UserProperty {
            property: f.get("mapper_property").to_string(),
        },
        _ => return Err(OpError::invalid("mapper_kind", "choose a kind")),
    };
    Ok(ClaimMapper {
        name: f.get("mapper_name").to_string(),
        claim: f.get("mapper_claim").to_string(),
        kind,
        access_token: f.checked("mapper_at"),
        id_token: f.checked("mapper_id"),
        userinfo: f.checked("mapper_userinfo"),
        clients: split_list(f.get("mapper_clients")),
    })
}

pub(crate) async fn roles_save(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let kind = f.get("kind").to_string();
    let rev: Option<i64> = f.get("revision").parse().ok();
    let edit: Result<SpecEdit, OpError> = match kind.as_str() {
        "role" => {
            let original = f.get("role_original").to_string();
            let def = RoleDef {
                name: f.get("role_name").to_string(),
                description: f.opt("role_description"),
                composites: split_list(f.get("role_composites")),
            };
            Ok(Box::new(move |s: &mut RealmSpec| {
                if original.is_empty() {
                    if s.role(&def.name).is_some() {
                        return Err(OpError::invalid(
                            "role_name",
                            format!("role {:?} exists", def.name),
                        ));
                    }
                    s.roles.push(def);
                } else {
                    let Some(r) = s.roles.iter_mut().find(|r| r.name == original) else {
                        return Err(OpError::invalid("role_name", "the role is gone"));
                    };
                    // The name is the key users are assigned by: kept.
                    r.description = def.description;
                    r.composites = def.composites;
                }
                Ok(())
            }))
        }
        "group" => {
            let original = f.get("group_original").to_string();
            let def = GroupDef {
                name: f.get("group_name").to_string(),
                parent: f.opt("group_parent"),
                realm_roles: values(&body, "group_realm_role"),
                client_roles: split_list(f.get("group_client_roles")),
                description: f.opt("group_description"),
            };
            Ok(Box::new(move |s: &mut RealmSpec| {
                if original.is_empty() {
                    if s.group(&def.name).is_some() {
                        return Err(OpError::invalid(
                            "group_name",
                            format!("group {:?} exists", def.name),
                        ));
                    }
                    s.groups.push(def);
                } else {
                    let Some(g) = s.groups.iter_mut().find(|g| g.name == original) else {
                        return Err(OpError::invalid("group_name", "the group is gone"));
                    };
                    g.parent = def.parent;
                    g.realm_roles = def.realm_roles;
                    g.client_roles = def.client_roles;
                    g.description = def.description;
                }
                Ok(())
            }))
        }
        "mapper" => mapper_from(&f).map(|m| {
            Box::new(move |s: &mut RealmSpec| {
                s.claim_mappers.push(m);
                Ok(())
            }) as SpecEdit
        }),
        _ => return (StatusCode::BAD_REQUEST, "unknown kind").into_response(),
    };
    let result = match edit {
        Ok(e) => c.update(&realm, rev, e).await.map(|_| ()),
        Err(e) => Err(e),
    };
    match result {
        Ok(()) => see_other(&format!("/ui/idp/{realm}/roles?done=saved#{kind}s")),
        Err(mut e) => {
            e.field = e.field.map(|x| roles_error_field(&x, &kind));
            let posted = form_map(&body);
            let (rf, gf, mf) = match kind.as_str() {
                "role" => (Some(posted), None, None),
                "group" => {
                    let mut g = posted;
                    g.insert(
                        "group_realm_roles".into(),
                        values(&body, "group_realm_role").join(","),
                    );
                    (None, Some(g), None)
                }
                _ => (None, None, Some(posted)),
            };
            let rec = c.realm(&realm).await.unwrap_or(rec);
            roles_render(
                &st,
                locale,
                &rv,
                &rt,
                &c,
                &rec,
                Errors::from_op(&e),
                None,
                rf,
                gf,
                mf,
                &RolesQuery::default(),
            )
            .await
        }
    }
}

pub(crate) async fn roles_action(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path((realm, action)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let name = f.get("name").to_string();
    let r: Result<&str, OpError> = match action.as_str() {
        "delete-role" => c
            .update(&realm, None, move |s| {
                s.roles.retain(|r| r.name != name);
                for r in &mut s.roles {
                    r.composites.retain(|x| *x != name);
                }
                for g in &mut s.groups {
                    g.realm_roles.retain(|x| *x != name);
                }
                s.account.default_roles.retain(|x| *x != name);
                Ok(())
            })
            .await
            .map(|_| "role-deleted"),
        "delete-group" => c
            .update(&realm, None, move |s| {
                if s.groups.iter().any(|g| g.parent.as_deref() == Some(&name)) {
                    return Err(OpError::invalid(
                        "group_name",
                        format!("group {name:?} has subgroups; delete or move them first"),
                    ));
                }
                s.groups.retain(|g| g.name != name);
                s.account.default_groups.retain(|x| *x != name);
                Ok(())
            })
            .await
            .map(|_| "group-deleted"),
        "delete-mapper" => c
            .update(&realm, None, move |s| {
                s.claim_mappers.retain(|m| m.name != name);
                Ok(())
            })
            .await
            .map(|_| "mapper-deleted"),
        "keycloak-mappers" => c
            .update(&realm, None, |s| {
                for m in helios_idp::authz::keycloak_mappers() {
                    if !s.claim_mappers.iter().any(|x| x.name == m.name) {
                        s.claim_mappers.push(m);
                    }
                }
                Ok(())
            })
            .await
            .map(|_| "mappers-added"),
        _ => return (StatusCode::NOT_FOUND, "unknown action").into_response(),
    };
    match r {
        Ok(k) => see_other(&format!("/ui/idp/{realm}/roles?done={k}")),
        Err(e) => {
            roles_render(
                &st,
                locale,
                &rv,
                &rt,
                &c,
                &rec,
                Errors::from_op(&e),
                None,
                None,
                None,
                None,
                &RolesQuery::default(),
            )
            .await
        }
    }
}

// ------------------------------------------------------------ client section

/// The P1 section of the client page.
pub(crate) struct ClientExtras {
    pub backchannel_uri: String,
    pub backchannel_session: bool,
    pub frontchannel_uri: String,
    pub require_mfa: bool,
    /// One role per line: `name | description | composite, composite`.
    pub roles: String,
}

fn roles_text(roles: &[RoleDef]) -> String {
    roles
        .iter()
        .map(|r| {
            let mut line = r.name.clone();
            if r.description.is_some() || !r.composites.is_empty() {
                line.push_str(" | ");
                line.push_str(r.description.as_deref().unwrap_or(""));
            }
            if !r.composites.is_empty() {
                line.push_str(" | ");
                line.push_str(&r.composites.join(", "));
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn roles_from_text(t: &str) -> Vec<RoleDef> {
    t.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| {
            let mut parts = l.splitn(3, '|').map(str::trim);
            let name = parts.next().unwrap_or("").to_string();
            let description = parts.next().filter(|d| !d.is_empty()).map(String::from);
            let composites = parts.next().map(split_list).unwrap_or_default();
            RoleDef {
                name,
                description,
                composites,
            }
        })
        .collect()
}

/// From the stored client, or from a failed post of this section.
pub(crate) fn client_extras(spec: &ClientSpec, posted: &[u8]) -> ClientExtras {
    let f = Form::parse(posted);
    if f.get("p1_form") == "client" {
        return ClientExtras {
            backchannel_uri: f.get("backchannelLogoutUri").to_string(),
            backchannel_session: f.checked("backchannelLogoutSessionRequired"),
            frontchannel_uri: f.get("frontchannelLogoutUri").to_string(),
            require_mfa: f.checked("requireMfa"),
            roles: f.get("client_roles").to_string(),
        };
    }
    ClientExtras {
        backchannel_uri: spec.backchannel_logout_uri.clone().unwrap_or_default(),
        backchannel_session: spec.backchannel_logout_session_required,
        frontchannel_uri: spec.frontchannel_logout_uri.clone().unwrap_or_default(),
        require_mfa: spec.require_mfa,
        roles: roles_text(&spec.roles),
    }
}

/// `POST /ui/idp/{realm}/clients/{client}/logout-roles`.
pub(crate) async fn client_save(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path((realm, client)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let Some(cur) = c
        .admin
        .list_clients(&rec.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .find(|r| r.spec.client_id == client)
    else {
        return (StatusCode::NOT_FOUND, "no such client").into_response();
    };
    let mut spec = cur.spec.clone();
    spec.backchannel_logout_uri = f.opt("backchannelLogoutUri");
    spec.backchannel_logout_session_required = f.checked("backchannelLogoutSessionRequired");
    spec.frontchannel_logout_uri = f.opt("frontchannelLogoutUri");
    spec.require_mfa = f.checked("requireMfa");
    spec.roles = roles_from_text(f.get("client_roles"));
    let rev = f.get("revision").parse().unwrap_or(cur.revision);
    match c.admin.update_client(&rec.id, spec, rev).await {
        Ok(_) => see_other(&format!(
            "/ui/idp/{realm}/clients/{client}?done=saved#logout-roles"
        )),
        Err(e) => {
            let mut e = OpError::from(e);
            e.field = e.field.map(|x| {
                if x.starts_with("roles") {
                    "client_roles".to_string()
                } else {
                    x
                }
            });
            super::manage::render_client_with(
                &st,
                locale,
                &rv,
                &rt,
                &c,
                &rec,
                &client,
                Errors::from_op(&e),
                &body,
            )
            .await
        }
    }
}

// ------------------------------------------------------------ user section

pub(crate) struct FactorRow {
    pub kind_key: &'static str,
    pub label: String,
    pub created: String,
    pub last_used: String,
    pub pending: bool,
}

/// The P1 section of the user page.
pub(crate) struct UserExtras {
    pub realm_roles: Vec<Choice>,
    pub client_roles: Vec<(String, Vec<Choice>)>,
    pub groups: Vec<Choice>,
    pub attributes: String,
    pub effective: String,
    pub factors: Vec<FactorRow>,
    pub any_roles: bool,
}

fn attributes_text(a: &BTreeMap<String, Vec<String>>) -> String {
    a.iter()
        .map(|(k, v)| format!("{k} = {}", v.join(", ")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn attributes_from_text(t: &str) -> Result<BTreeMap<String, Vec<String>>, String> {
    let mut out = BTreeMap::new();
    for l in t.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let Some((k, v)) = l.split_once('=') else {
            return Err(format!("{l:?}: use name = value, value"));
        };
        let k = k.trim();
        if k.is_empty() || k.len() > 100 || k.contains(char::is_whitespace) {
            return Err(format!("{k:?} is not an attribute name"));
        }
        out.insert(k.to_string(), split_list(v));
    }
    Ok(out)
}

pub(crate) async fn user_extras(c: &IdpConsole, rec: &RealmRecord, u: &RealmUser) -> UserExtras {
    let s = &rec.spec;
    let a = &u.authz;
    let clients = client_roles_of(c, rec).await;
    let mut client_defs = helios_idp::authz::ClientRoleDefs::new();
    for (cid, roles) in &clients {
        client_defs.insert(cid.clone(), roles.clone());
    }
    let eff = helios_idp::authz::effective_roles(s, &client_defs, u);
    let mut effective: Vec<String> = eff.realm.iter().cloned().collect();
    for (cid, rs) in &eff.client {
        effective.extend(rs.iter().map(|r| format!("{cid}:{r}")));
    }
    let factors = c
        .admin
        .list_credentials(&rec.id, &u.id)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|cr| FactorRow {
            kind_key: match cr.kind.as_str() {
                "totp" => "idpc-factor-totp",
                "webauthn" => "idpc-factor-webauthn",
                "recovery-code" => "idpc-factor-recovery",
                _ => "idpc-factor-other",
            },
            label: cr
                .meta
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            created: cr.created_at.format("%Y-%m-%d %H:%M UTC").to_string(),
            last_used: cr
                .last_used_at
                .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string())
                .unwrap_or_default(),
            pending: cr
                .meta
                .get("pending")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        })
        .collect();
    UserExtras {
        realm_roles: s
            .roles
            .iter()
            .map(|r| Choice {
                value: r.name.clone(),
                label: r.name.clone(),
                checked: a.realm_roles.contains(&r.name),
            })
            .collect(),
        client_roles: clients
            .iter()
            .map(|(cid, roles)| {
                let have = a.client_roles.get(cid).cloned().unwrap_or_default();
                (
                    cid.clone(),
                    roles
                        .iter()
                        .map(|r| Choice {
                            value: format!("{cid}:{}", r.name),
                            label: r.name.clone(),
                            checked: have.contains(&r.name),
                        })
                        .collect(),
                )
            })
            .collect(),
        groups: s
            .groups
            .iter()
            .map(|g| Choice {
                value: g.name.clone(),
                label: s.group_path(&g.name),
                checked: a.groups.contains(&g.name),
            })
            .collect(),
        attributes: attributes_text(&a.attributes),
        effective: effective.join(", "),
        factors,
        any_roles: !s.roles.is_empty() || !s.groups.is_empty() || !clients.is_empty(),
    }
}

/// `POST /ui/idp/{realm}/users/{user}/roles`.
pub(crate) async fn user_roles_save(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    headers: HeaderMap,
    principal: Option<Extension<ConsolePrincipal>>,
    Path((realm, user)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let Ok(Some(mut u)) = c.admin.runtime().store().get_user(&rec.id, &user).await else {
        return (StatusCode::NOT_FOUND, "no such user").into_response();
    };
    let attrs = match attributes_from_text(f.get("user_attributes")) {
        Ok(a) => a,
        Err(m) => {
            return super::manage::render_user_with(
                &st,
                locale,
                &rv,
                &rt,
                &c,
                &rec,
                &user,
                Errors::default().field("user_attributes", m),
                &headers,
                principal.as_ref().map(|p| &p.0),
            )
            .await;
        }
    };
    u.authz.realm_roles = values(&body, "user_realm_role");
    u.authz.groups = values(&body, "user_group");
    let mut cr: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for v in values(&body, "user_client_role") {
        if let Some((cid, r)) = v.rsplit_once(':') {
            cr.entry(cid.to_string()).or_default().push(r.to_string());
        }
    }
    u.authz.client_roles = cr;
    u.authz.attributes = attrs;
    match c.admin.update_user(&rec.id, u).await {
        Ok(_) => see_other(&format!("/ui/idp/{realm}/users/{user}?done=saved#roles")),
        Err(e) => {
            super::manage::render_user_with(
                &st,
                locale,
                &rv,
                &rt,
                &c,
                &rec,
                &user,
                Errors::from_op(&OpError::from(e)),
                &headers,
                principal.as_ref().map(|p| &p.0),
            )
            .await
        }
    }
}

/// `POST /ui/idp/{realm}/users/{user}/reset-mfa`.
pub(crate) async fn user_reset_mfa(Path((realm, user)): Path<(String, String)>) -> Response {
    let (c, rec) = ctx!(c, realm);
    match c.admin.reset_mfa(&rec.id, &user, None).await {
        Ok(_) => see_other(&format!("/ui/idp/{realm}/users/{user}?done=mfa-reset")),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

/// `POST /ui/idp/{realm}/users/{user}/logout-all`.
pub(crate) async fn user_logout_all(Path((realm, user)): Path<(String, String)>) -> Response {
    let (c, rec) = ctx!(c, realm);
    match c.admin.logout_user(&rec.id, &user).await {
        Ok(_) => see_other(&format!(
            "/ui/idp/{realm}/users/{user}?done=signed-out-everywhere"
        )),
        Err(e) => (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

// ------------------------------------------------------------ settings section

/// The P1 sections of the settings page.
pub(crate) struct RealmExtras {
    pub mfa: &'static str,
    pub otp_enabled: bool,
    pub otp_digits: u32,
    pub otp_period: u32,
    pub otp_algorithm: &'static str,
    pub otp_skew: String,
    pub backoff: bool,
    pub lockout_max: String,
    pub ip_factor: String,
    pub reset_password: bool,
    pub verify_email: bool,
    pub registration: bool,
    pub registration_kind: &'static str,
    pub default_roles: Vec<Choice>,
    pub default_groups: Vec<Choice>,
    pub edit_profile: bool,
    pub login_with_email: bool,
    pub reset_ttl: String,
    pub verify_ttl: String,
    pub smtp_on: bool,
    pub smtp_host: String,
    pub smtp_port: String,
    pub smtp_encryption: &'static str,
    pub smtp_username: String,
    pub smtp_from: String,
    pub smtp_from_name: String,
    /// Whether a realm SMTP password is stored (never shown).
    pub smtp_password_set: bool,
    pub keys_available: bool,
}

impl RealmExtras {
    /// Whether select `field` currently has `v` (template options).
    /// `ds::field_select` options of a P1 select (`field` as in [`Self::sel`]).
    pub fn opts(&self, i18n: &I18n, field: &str) -> Vec<helios_ui_chrome::ds::Opt> {
        use helios_ui_chrome::ds::Opt;
        let keyed: &[(&str, &str)] = match field {
            "kind" => &[
                ("patient", "idpc-user-kind-patient"),
                ("practitioner", "idpc-user-kind-practitioner"),
                ("related-person", "idpc-user-kind-related-person"),
                ("staff", "idpc-user-kind-staff"),
            ],
            "encryption" => &[
                ("starttls", "idpc-smtp-starttls"),
                ("tls", "idpc-smtp-tls"),
                ("none", "idpc-smtp-none"),
            ],
            _ => &[],
        };
        if !keyed.is_empty() {
            return keyed
                .iter()
                .map(|(v, k)| Opt::new(*v, i18n.t(k)).selected(self.sel(field, v)))
                .collect();
        }
        let plain: &[&str] = match field {
            "digits" => &["6", "8"],
            "period" => &["30", "60"],
            "algorithm" => &["SHA1", "SHA256", "SHA512"],
            _ => &[],
        };
        plain
            .iter()
            .map(|v| {
                let label = if field == "period" {
                    format!("{v} s")
                } else {
                    (*v).to_string()
                };
                Opt::new(*v, label).selected(self.sel(field, v))
            })
            .collect()
    }

    pub fn sel(&self, field: &str, v: &str) -> bool {
        match field {
            "mfa" => self.mfa == v,
            "digits" => self.otp_digits.to_string() == v,
            "period" => self.otp_period.to_string() == v,
            "algorithm" => self.otp_algorithm == v,
            "kind" => self.registration_kind == v,
            "encryption" => self.smtp_encryption == v,
            _ => false,
        }
    }
}

fn kind_str(k: UserKind) -> &'static str {
    match k {
        UserKind::Patient => "patient",
        UserKind::Practitioner => "practitioner",
        UserKind::RelatedPerson => "related-person",
        UserKind::Staff => "staff",
    }
}

pub(crate) fn realm_extras(c: &IdpConsole, s: &RealmSpec) -> RealmExtras {
    let sec = &s.security;
    let acc = &s.account;
    let smtp = acc.smtp.as_ref();
    RealmExtras {
        // Second factors with no method turned on are off in effect (no one
        // can enrol one): show that, not the stored "optional" a new realm
        // starts with, so the page tells the truth and a save stays
        // coherent (C9).
        mfa: match sec.mfa {
            _ if !sec.mfa_available() => "off",
            MfaPolicy::Off => "off",
            MfaPolicy::Optional => "optional",
            MfaPolicy::Required => "required",
        },
        otp_enabled: sec.otp.enabled,
        otp_digits: sec.otp.digits,
        otp_period: sec.otp.period,
        otp_algorithm: sec.otp.algorithm.as_str(),
        otp_skew: sec.otp.skew.to_string(),
        backoff: sec.lockout_backoff,
        lockout_max: sec.lockout_max_secs.to_string(),
        ip_factor: sec.lockout_ip_factor.to_string(),
        reset_password: acc.reset_password,
        verify_email: acc.verify_email,
        registration: acc.registration,
        registration_kind: kind_str(acc.registration_kind),
        default_roles: s
            .roles
            .iter()
            .map(|r| Choice {
                value: r.name.clone(),
                label: r.name.clone(),
                checked: acc.default_roles.contains(&r.name),
            })
            .collect(),
        default_groups: s
            .groups
            .iter()
            .map(|g| Choice {
                value: g.name.clone(),
                label: s.group_path(&g.name),
                checked: acc.default_groups.contains(&g.name),
            })
            .collect(),
        edit_profile: acc.edit_profile,
        login_with_email: acc.login_with_email,
        reset_ttl: acc.reset_link_ttl_secs.to_string(),
        verify_ttl: acc.verify_link_ttl_secs.to_string(),
        smtp_on: smtp.is_some(),
        smtp_host: smtp.map(|m| m.host.clone()).unwrap_or_default(),
        smtp_port: smtp.map(|m| m.port.to_string()).unwrap_or_default(),
        smtp_encryption: match smtp.map(|m| m.encryption).unwrap_or_default() {
            SmtpEncryption::None => "none",
            SmtpEncryption::Starttls => "starttls",
            SmtpEncryption::Tls => "tls",
        },
        smtp_username: smtp.and_then(|m| m.username.clone()).unwrap_or_default(),
        smtp_from: smtp.map(|m| m.from.clone()).unwrap_or_default(),
        smtp_from_name: smtp.and_then(|m| m.from_name.clone()).unwrap_or_default(),
        smtp_password_set: smtp.is_some_and(|m| m.password.is_some()),
        keys_available: c.keys_available(),
    }
}

fn num<T: std::str::FromStr>(f: &Form, name: &str, errs: &mut Errors) -> Option<T> {
    let v = f.get(name);
    if v.is_empty() {
        errs.fields
            .insert(name.into(), "enter a whole number".into());
        return None;
    }
    match v.parse() {
        Ok(n) => Some(n),
        Err(_) => {
            errs.fields
                .insert(name.into(), "enter a whole number".into());
            None
        }
    }
}

/// Applies the posted P1 settings to `spec` (the SMTP password through
/// the key ring). Errors are collected in `errs`.
pub(crate) fn apply_realm_form(
    c: &IdpConsole,
    rec: &RealmRecord,
    f: &Form,
    body: &[u8],
    spec: &mut RealmSpec,
    errs: &mut Errors,
) {
    let sec = &mut spec.security;
    sec.mfa = match f.get("security.mfa") {
        "off" => MfaPolicy::Off,
        "required" => MfaPolicy::Required,
        _ => MfaPolicy::Optional,
    };
    sec.otp.enabled = f.checked("security.otp.enabled");
    if let Some(n) = num(f, "security.otp.digits", errs) {
        sec.otp.digits = n;
    }
    if let Some(n) = num(f, "security.otp.period", errs) {
        sec.otp.period = n;
    }
    if let Some(n) = num(f, "security.otp.skew", errs) {
        sec.otp.skew = n;
    }
    sec.otp.algorithm = match f.get("security.otp.algorithm") {
        "SHA256" => OtpAlgorithm::Sha256,
        "SHA512" => OtpAlgorithm::Sha512,
        _ => OtpAlgorithm::Sha1,
    };
    sec.lockout_backoff = f.checked("security.lockoutBackoff");
    if let Some(n) = num(f, "security.lockoutMaxSecs", errs) {
        sec.lockout_max_secs = n;
    }
    if let Some(n) = num(f, "security.lockoutIpFactor", errs) {
        sec.lockout_ip_factor = n;
    }
    // "Optional" or "required" second factors need a method users can enrol;
    // without one the policy silently did nothing (C9).
    if sec.mfa != MfaPolicy::Off && !(sec.otp.enabled || sec.webauthn.enabled) {
        errs.fields.insert(
            "security.mfa".into(),
            "turn on the authenticator app (or security keys) to offer second factors, or set second factors to off".into(),
        );
    }
    let acc = &mut spec.account;
    acc.reset_password = f.checked("account.resetPassword");
    acc.verify_email = f.checked("account.verifyEmail");
    acc.registration = f.checked("account.registration");
    acc.registration_kind = match f.get("account.registrationKind") {
        "practitioner" => UserKind::Practitioner,
        "related-person" => UserKind::RelatedPerson,
        "staff" => UserKind::Staff,
        _ => UserKind::Patient,
    };
    acc.default_roles = values(body, "account.defaultRoles");
    acc.default_groups = values(body, "account.defaultGroups");
    acc.edit_profile = f.checked("account.editProfile");
    acc.login_with_email = f.checked("account.loginWithEmail");
    if let Some(n) = num(f, "account.resetLinkTtlSecs", errs) {
        acc.reset_link_ttl_secs = n;
    }
    if let Some(n) = num(f, "account.verifyLinkTtlSecs", errs) {
        acc.verify_link_ttl_secs = n;
    }
    if !f.checked("smtp_on") {
        acc.smtp = None;
        return;
    }
    let port = match f.get("account.smtp.port") {
        "" => 587,
        p => match p.parse::<u16>() {
            Ok(n) => n,
            Err(_) => {
                errs.fields
                    .insert("account.smtp.port".into(), "1..65535".into());
                587
            }
        },
    };
    let stored = rec
        .spec
        .account
        .smtp
        .as_ref()
        .and_then(|m| m.password.clone());
    let input = if f.checked("account.smtp.password_clear") {
        SecretInput::Clear
    } else if let Some(p) = f.opt("account.smtp.password") {
        SecretInput::Set(p)
    } else {
        SecretInput::Keep
    };
    let ring = c.admin.runtime().key_ring().cloned();
    let password = match input.apply(
        stored,
        ring.as_deref(),
        &helios_idp::realm::smtp_password_aad(&rec.id),
    ) {
        Ok(p) => p,
        Err(e) => {
            errs.fields
                .insert("account.smtp.password".into(), e.to_string());
            None
        }
    };
    acc.smtp = Some(SmtpSettings {
        host: f.get("account.smtp.host").to_string(),
        port,
        encryption: match f.get("account.smtp.encryption") {
            "none" => SmtpEncryption::None,
            "tls" => SmtpEncryption::Tls,
            _ => SmtpEncryption::Starttls,
        },
        username: f.opt("account.smtp.username"),
        password,
        from: f.get("account.smtp.from").to_string(),
        from_name: f.opt("account.smtp.fromName"),
    });
}

/// `POST /ui/idp/{realm}/settings/mfa-account`.
pub(crate) async fn settings_save(
    State(st): State<WebState>,
    locale: RequestLocale,
    rv: RequestVersion,
    rt: RequestTenant,
    Path(realm): Path<String>,
    body: Bytes,
) -> Response {
    let (c, rec) = ctx!(c, realm);
    let f = Form::parse(&body);
    let mut errs = Errors::default();
    let mut spec = rec.spec.clone();
    apply_realm_form(&c, &rec, &f, &body, &mut spec, &mut errs);
    let rev: Option<i64> = f.get("revision").parse().ok();
    if errs.is_empty() {
        match c
            .update(&realm, rev, move |s| {
                *s = spec;
                Ok(())
            })
            .await
        {
            Ok(_) => {
                return see_other(&format!("/ui/idp/{realm}/settings?done=saved#mfa"));
            }
            Err(e) => errs = Errors::from_op(&e),
        }
    }
    let rec = c.realm(&realm).await.unwrap_or(rec);
    super::manage::settings_render_with(&st, locale, &rv, &rt, &c, &rec, errs).await
}

// ------------------------------------------------------------ sessions panel

pub(crate) struct LogoutRow {
    pub status_key: &'static str,
    pub client: String,
    pub uri: String,
    pub tone: &'static str,
    pub attempts: u32,
    pub created: String,
    pub error: String,
}

pub(crate) async fn logout_rows(c: &IdpConsole, rec: &RealmRecord) -> Vec<LogoutRow> {
    c.admin
        .runtime()
        .store()
        .list_logouts(&rec.id, 50)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|d| LogoutRow {
            status_key: match d.status.as_str() {
                "delivered" => "idpc-logouts-status-delivered",
                "failed" => "idpc-logouts-status-failed",
                _ => "idpc-logouts-status-pending",
            },
            tone: match d.status.as_str() {
                "delivered" => "ok",
                "failed" => "danger",
                _ => "warn",
            },
            client: d.client_id,
            uri: d.uri,
            attempts: d.attempts,
            created: d.created_at.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
            error: d.last_error.unwrap_or_default(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_text_roundtrip() {
        let roles = vec![
            RoleDef {
                name: "admin".into(),
                description: Some("All".into()),
                composites: vec!["editor".into(), "viewer".into()],
            },
            RoleDef {
                name: "viewer".into(),
                description: None,
                composites: vec![],
            },
        ];
        let t = roles_text(&roles);
        assert_eq!(t, "admin | All | editor, viewer\nviewer");
        assert_eq!(roles_from_text(&t), roles);
    }

    #[test]
    fn attributes_parse() {
        let a = attributes_from_text("dept = icu, er\n\nsite=north").unwrap();
        assert_eq!(a["dept"], ["icu", "er"]);
        assert_eq!(attributes_text(&a), "dept = icu, er\nsite = north");
        assert!(attributes_from_text("no equals").is_err());
        assert!(attributes_from_text("bad key = x").is_err());
    }

    #[test]
    fn error_fields_map_to_inputs() {
        assert_eq!(roles_error_field("roles[2].name", "role"), "role_name");
        assert_eq!(
            roles_error_field("roles[0].composites", "role"),
            "role_composites"
        );
        assert_eq!(
            roles_error_field("groups[1].parent", "group"),
            "group_parent"
        );
        assert_eq!(
            roles_error_field("claimMappers[0].claim", "mapper"),
            "mapper_claim"
        );
    }
}

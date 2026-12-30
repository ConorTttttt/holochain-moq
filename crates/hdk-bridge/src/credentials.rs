//! One small signing credential per job, instead of one for every function of a cell.
//!
//! A credential is a capability grant on the agent's source chain plus the secret and signing key
//! that satisfy it. Whoever holds both can call the granted functions, also from another node of
//! the network, so each [`Scope`] grants only what one job needs. See decision 4 in
//! `docs/sprint36/OWNER-DECISIONS.md`.

use std::collections::{BTreeSet, HashSet};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use async_trait::async_trait;
use ed25519_dalek::SigningKey;
use holo_hash::{ActionHash, AgentPubKey};
use holochain_client::{
    AdminWebsocket, AllowedOrigins, AppWebsocket, CellId, CellInfo, ClientAgentSigner,
    ConductorApiError, ExternIO, GrantedFunctions, SigningCredentials, ZomeCallTarget,
};
use holochain_conductor_api::ExternalApiWireError;
use holochain_moq_node::DirectoryError;
use holochain_zome_types::capability::GrantZomeCallCapabilityGrant;
use holochain_zome_types::prelude::{
    GrantConstraint, GrantZomeCallCapabilityPayload, ZomeCallGrant, CAP_SECRET_BYTES,
};
use rand::{rngs::OsRng, RngCore};
use tokio::sync::Mutex;

use crate::{connection_error, ConductorConfig, ZomeCaller, SOCIAL_ZOME_NAME, ZOME_NAME};

/// Start of the tag of every grant this crate makes. No other program may use it: [`connect`]
/// revokes grants with this prefix that belong to another run.
///
/// [`connect`]: crate::HolochainPeerDirectory::connect
pub const GRANT_TAG_PREFIX: &str = "holochain-moq/v1/";

/// The functions one credential may call.
#[derive(Debug, PartialEq, Eq)]
pub struct Scope {
    /// The grant's tag is [`GRANT_TAG_PREFIX`], this name, a slash and the run id.
    pub name: &'static str,
    pub functions: &'static [&'static str],
}

impl Scope {
    pub fn tag(&self, run_id: &str) -> String {
        format!("{GRANT_TAG_PREFIX}{}/{run_id}", self.name)
    }
}

/// All credentials for one DNA. The first scope is the one opened on connecting; the others are
/// created when one of their functions is first needed.
#[derive(Debug, PartialEq, Eq)]
pub struct CellScopes {
    pub zome: &'static str,
    pub scopes: &'static [Scope],
}

/// The `moq_directory` DNA.
pub static DIRECTORY: CellScopes = CellScopes {
    zome: ZOME_NAME,
    scopes: &[
        Scope {
            name: "directory-read",
            functions: &[
                "get_session",
                "list_live_sessions",
                "get_peer",
                "get_endpoint_advertisements",
                "get_stream",
                "list_streams",
            ],
        },
        Scope {
            name: "directory-publish",
            functions: &[
                "publish_session",
                "publish_endpoint",
                "publish_endpoint_advertisement",
                "create_stream",
            ],
        },
        Scope {
            name: "directory-sign",
            functions: &["sign_admission_proof"],
        },
    ],
};

/// The `moq_social` DNA.
pub static SOCIAL: CellScopes = CellScopes {
    zome: SOCIAL_ZOME_NAME,
    scopes: &[
        Scope {
            name: "social-read",
            functions: &[
                "get_latest_profile",
                "get_following",
                "get_followers",
                "get_channels_by_category",
                "get_moderators",
                "get_banned_users",
            ],
        },
        Scope {
            name: "social-write",
            functions: &[
                "publish_profile",
                "follow_channel",
                "unfollow_channel",
                "set_channel_category",
                "remove_channel_category",
                "assign_moderator",
                "revoke_moderator",
                "ban_user",
                "unban_user",
            ],
        },
    ],
};

/// The id of this run of the program, in the tag of its grants.
pub(crate) fn process_run_id() -> String {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| format!("{:016x}", OsRng.next_u64())).clone()
}

/// Create a credential for `scope` only, by writing its grant to the cell's source chain.
///
/// Not `AdminWebsocket::authorize_signing_credentials`: that gives every program that uses the
/// client library the same tag, and hides the action hash that revoking needs.
pub async fn issue(
    admin: &AdminWebsocket,
    cell_id: &CellId,
    zome: &str,
    scope: &Scope,
    run_id: &str,
) -> Result<(SigningCredentials, ActionHash), ConductorApiError> {
    let mut seed = [0u8; 32];
    OsRng.fill_bytes(&mut seed);
    let keypair = SigningKey::from_bytes(&seed);
    let signing_agent_key = AgentPubKey::from_raw_32(keypair.verifying_key().as_bytes().to_vec());
    let mut cap_secret = [0u8; CAP_SECRET_BYTES];
    OsRng.fill_bytes(&mut cap_secret);

    let functions: HashSet<_> = scope
        .functions
        .iter()
        .map(|f| (zome.into(), (*f).into()))
        .collect();
    let grant = admin
        .grant_zome_call_capability(GrantZomeCallCapabilityPayload {
            cell_id: cell_id.clone(),
            cap_grant: GrantZomeCallCapabilityGrant {
                tag: scope.tag(run_id),
                constraint: GrantConstraint::Assigned {
                    secret: cap_secret.into(),
                    assignees: BTreeSet::from([signing_agent_key.clone()]),
                },
                grant: ZomeCallGrant {
                    functions: GrantedFunctions::Listed(functions),
                },
            },
        })
        .await?;

    let credentials = SigningCredentials {
        signing_agent_key,
        keypair,
        cap_secret: cap_secret.into(),
    };
    Ok((credentials, grant))
}

/// Revoke the grants that earlier runs left on this cell, for example after a crash. A copy of the
/// program that is still running loses its credentials too, and makes new ones on its next call.
/// Best effort: what cannot be revoked now is tried again at the next start.
async fn revoke_other_runs(admin: &AdminWebsocket, config: &ConductorConfig, cell_id: &CellId) {
    let listed = admin
        .list_capability_grants(config.installed_app_id.clone(), false)
        .await;
    let cells = match listed {
        Ok(info) => info.0,
        Err(e) => {
            tracing::warn!("could not list old credentials: {e}");
            return;
        }
    };
    let own = format!("/{}", config.run_id);
    let leftovers = cells
        .into_iter()
        .filter(|(id, _)| id == cell_id)
        .flat_map(|(_, grants)| grants)
        .filter(|g| {
            let tag = &g.cap_grant.tag;
            tag.starts_with(GRANT_TAG_PREFIX) && !tag.ends_with(&own)
        });
    for grant in leftovers {
        if let Err(e) = admin
            .revoke_zome_call_capability(cell_id.clone(), grant.action_hash)
            .await
        {
            tracing::warn!("could not revoke an old credential: {e}");
        }
    }
}

/// An open scope: its connection, and the grant to revoke in the end.
struct OpenScope {
    app_ws: AppWebsocket,
    grant: ActionHash,
}

/// A [`ZomeCaller`] that signs each call with the credential of the function's scope. Every scope
/// has its own websocket, because a client connection holds one credential per cell.
pub(crate) struct ScopedCaller {
    config: ConductorConfig,
    cell: &'static CellScopes,
    cell_id: CellId,
    agent: AgentPubKey,
    /// Same order as `cell.scopes`. `None` until the scope is first needed.
    connections: Vec<Mutex<Option<OpenScope>>>,
    /// Set by `close`. No credential is created after that.
    closed: AtomicBool,
}

impl ScopedCaller {
    /// Find the cell of `config.role_name` and open its first scope.
    pub(crate) async fn connect(
        config: ConductorConfig,
        cell: &'static CellScopes,
    ) -> Result<Self, DirectoryError> {
        let admin = AdminWebsocket::connect(config.admin_addr, Some(config.origin.clone()))
            .await
            .map_err(connection_error)?;
        let cell_id = find_cell(&admin, &config).await?;
        revoke_other_runs(&admin, &config, &cell_id).await;
        let first = open(&admin, &config, &cell_id, cell.zome, &cell.scopes[0])
            .await
            .map_err(connection_error)?;
        let agent = first.app_ws.my_pub_key.clone();
        let mut connections: Vec<_> = cell.scopes.iter().map(|_| Mutex::new(None)).collect();
        connections[0] = Mutex::new(Some(first));
        Ok(Self {
            config,
            cell,
            cell_id,
            agent,
            connections,
            closed: AtomicBool::new(false),
        })
    }

    fn scope_index(&self, fn_name: &str) -> Result<usize, ConductorApiError> {
        self.cell
            .scopes
            .iter()
            .position(|s| s.functions.contains(&fn_name))
            .ok_or_else(|| unauthorized(fn_name))
    }

    async fn admin(&self) -> Result<AdminWebsocket, ConductorApiError> {
        AdminWebsocket::connect(self.config.admin_addr, Some(self.config.origin.clone())).await
    }

    /// The connection that may call `fn_name`, opened now if this is the first use of its scope.
    /// `refused` is a grant the conductor no longer accepts; it is replaced if still in use.
    async fn connection(
        &self,
        fn_name: &str,
        refused: Option<&ActionHash>,
    ) -> Result<(AppWebsocket, ActionHash), ConductorApiError> {
        let index = self.scope_index(fn_name)?;
        // Held while opening, so that concurrent first calls create one credential.
        let mut slot = self.connections[index].lock().await;
        if self.closed.load(Ordering::SeqCst) {
            return Err(unauthorized(fn_name));
        }
        if let Some(scope) = &*slot {
            if refused != Some(&scope.grant) {
                return Ok((scope.app_ws.clone(), scope.grant.clone()));
            }
        }
        let scope = open(
            &self.admin().await?,
            &self.config,
            &self.cell_id,
            self.cell.zome,
            &self.cell.scopes[index],
        )
        .await?;
        let opened = (scope.app_ws.clone(), scope.grant.clone());
        *slot = Some(scope);
        Ok(opened)
    }

    async fn call_once(
        &self,
        app_ws: &AppWebsocket,
        fn_name: &str,
        payload: ExternIO,
    ) -> Result<ExternIO, ConductorApiError> {
        app_ws
            .call_zome(
                ZomeCallTarget::CellId(self.cell_id.clone()),
                self.cell.zome.into(),
                fn_name.into(),
                payload,
            )
            .await
    }
}

#[async_trait]
impl ZomeCaller for ScopedCaller {
    fn local_agent(&self) -> AgentPubKey {
        self.agent.clone()
    }

    async fn prepare(&self, fn_name: &str) -> Result<(), ConductorApiError> {
        self.connection(fn_name, None).await.map(|_| ())
    }

    async fn call(&self, fn_name: &str, payload: ExternIO) -> Result<ExternIO, ConductorApiError> {
        let (app_ws, grant) = self.connection(fn_name, None).await?;
        let mut result = self.call_once(&app_ws, fn_name, payload.clone()).await;
        if matches!(&result, Err(e) if is_revoked(e)) {
            // Another copy of the program revoked our grant when it started. The conductor checks
            // the grant before it runs the function, so repeating the call cannot do it twice.
            let (app_ws, _) = self.connection(fn_name, Some(&grant)).await?;
            result = self.call_once(&app_ws, fn_name, payload).await;
        }
        result.map_err(|e| without_secret(fn_name, e))
    }

    async fn close(&self) -> Result<(), ConductorApiError> {
        self.closed.store(true, Ordering::SeqCst);
        let mut grants = Vec::new();
        for slot in &self.connections {
            // Waits for a scope that is being opened, so that its grant is revoked as well.
            grants.extend(slot.lock().await.take().map(|scope| scope.grant));
        }
        if grants.is_empty() {
            return Ok(());
        }
        let admin = self.admin().await?;
        let mut result = Ok(());
        for grant in grants {
            // Try the others even if one fails.
            let revoked = admin
                .revoke_zome_call_capability(self.cell_id.clone(), grant)
                .await;
            result = result.and(revoked);
        }
        result
    }
}

fn unauthorized(fn_name: &str) -> ConductorApiError {
    ConductorApiError::ExternalApiWireError(ExternalApiWireError::ZomeCallUnauthorized(format!(
        "no valid credential for {fn_name}"
    )))
}

/// Whether the conductor refused a call because no valid grant matches its credential.
fn is_revoked(e: &ConductorApiError) -> bool {
    matches!(
        e,
        ConductorApiError::ExternalApiWireError(ExternalApiWireError::ZomeCallUnauthorized(text))
            if text.contains("BadCapGrant")
    )
}

/// The conductor's text for a refused call contains the capability secret, and errors are logged.
pub(crate) fn without_secret(fn_name: &str, e: ConductorApiError) -> ConductorApiError {
    match e {
        ConductorApiError::ExternalApiWireError(ExternalApiWireError::ZomeCallUnauthorized(_)) => {
            unauthorized(fn_name)
        }
        other => other,
    }
}

async fn find_cell(
    admin: &AdminWebsocket,
    config: &ConductorConfig,
) -> Result<CellId, DirectoryError> {
    let app_info = admin
        .list_apps(None)
        .await
        .map_err(connection_error)?
        .into_iter()
        .find(|a| a.installed_app_id == config.installed_app_id)
        .ok_or_else(|| {
            DirectoryError::BackendConnectionFailed(
                format!("app {:?} is not installed", config.installed_app_id).into(),
            )
        })?;
    app_info
        .cell_info
        .get(&config.role_name)
        .and_then(|cells| {
            cells.iter().find_map(|c| match c {
                CellInfo::Provisioned(p) => Some(p.cell_id.clone()),
                _ => None,
            })
        })
        .ok_or_else(|| {
            DirectoryError::BackendConnectionFailed(
                format!(
                    "app has no provisioned cell for role {:?}",
                    config.role_name
                )
                .into(),
            )
        })
}

/// Create the credential for `scope` and a connection that signs with it.
async fn open(
    admin: &AdminWebsocket,
    config: &ConductorConfig,
    cell_id: &CellId,
    zome: &str,
    scope: &Scope,
) -> Result<OpenScope, ConductorApiError> {
    let (credentials, grant) = issue(admin, cell_id, zome, scope, &config.run_id).await?;
    let signer = ClientAgentSigner::default();
    signer.add_credentials(cell_id.clone(), credentials);

    let origins = AllowedOrigins::from(config.origin.clone());
    // The conductor keeps app interfaces across restarts and never removes them, so reuse ours.
    let existing = admin.list_app_interfaces().await?.into_iter().find(|i| {
        i.installed_app_id.as_ref() == Some(&config.installed_app_id)
            && i.allowed_origins == origins
    });
    let app_port = match existing {
        Some(interface) => interface.port,
        None => {
            admin
                .attach_app_interface(0, None, origins, Some(config.installed_app_id.clone()))
                .await?
        }
    };
    let token = admin
        .issue_app_auth_token(config.installed_app_id.clone().into())
        .await?
        .token;
    let app_ws = AppWebsocket::connect(
        (Ipv4Addr::LOCALHOST, app_port),
        token,
        signer.into(),
        Some(config.origin.clone()),
    )
    .await?;
    Ok(OpenScope { app_ws, grant })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The functions a coordinator zome exports, read from its source.
    fn exported(source: &str) -> BTreeSet<&str> {
        source
            .split("#[hdk_extern]")
            .skip(1)
            .map(|rest| {
                let after = rest.split_once("pub fn ").expect("an exported function").1;
                after.split_once('(').expect("its arguments").0
            })
            .collect()
    }

    fn assert_covers(cell: &CellScopes, source: &str) {
        let granted: Vec<&str> = cell
            .scopes
            .iter()
            .flat_map(|s| s.functions.iter().copied())
            .collect();
        let unique: BTreeSet<&str> = granted.iter().copied().collect();
        assert_eq!(granted.len(), unique.len(), "a function is in two scopes");
        assert_eq!(unique, exported(source));
    }

    #[test]
    fn every_directory_function_is_in_exactly_one_scope() {
        assert_covers(
            &DIRECTORY,
            include_str!("../../../dna/coordinator/src/lib.rs"),
        );
    }

    #[test]
    fn every_social_function_is_in_exactly_one_scope() {
        assert_covers(
            &SOCIAL,
            include_str!("../../../dnas/moq_social/coordinator/src/lib.rs"),
        );
    }

    #[test]
    fn only_a_refused_grant_counts_as_revoked() {
        let wire = |e| ConductorApiError::ExternalApiWireError(e);
        let refused = "reason BadCapGrant, cap secret Some([1])".to_string();
        assert!(is_revoked(&wire(
            ExternalApiWireError::ZomeCallUnauthorized(refused.clone())
        )));
        assert!(!is_revoked(&wire(
            ExternalApiWireError::ZomeCallUnauthorized("reason BadNonce".into())
        )));
        assert!(!is_revoked(&wire(ExternalApiWireError::RibosomeError(
            refused
        ))));
    }

    #[test]
    fn a_refused_call_does_not_repeat_the_secret() {
        let refused = ConductorApiError::ExternalApiWireError(
            ExternalApiWireError::ZomeCallUnauthorized("cap secret Some([1, 2, 3])".into()),
        );
        let e = without_secret("get_peer", refused);
        assert!(
            matches!(
                &e,
                ConductorApiError::ExternalApiWireError(
                    ExternalApiWireError::ZomeCallUnauthorized(_)
                )
            ),
            "still the same kind of error"
        );
        let text = format!("{e} {e:?}");
        assert!(text.contains("get_peer"), "{text}");
        assert!(!text.contains("secret"), "{text}");
    }
}

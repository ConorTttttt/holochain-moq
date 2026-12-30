//! One small signing credential per job, instead of one for every function of a cell.
//!
//! A credential is a capability grant on the agent's source chain plus the secret and signing key
//! that satisfy it. Whoever holds both can call the granted functions, also from another node of
//! the network, so each [`Scope`] grants only what one job needs. See decision 4 in
//! `docs/sprint36/OWNER-DECISIONS.md`.

use std::collections::{BTreeSet, HashSet};
use std::net::Ipv4Addr;

use async_trait::async_trait;
use ed25519_dalek::SigningKey;
use holo_hash::AgentPubKey;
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

/// Start of the tag of every grant this crate makes.
pub const GRANT_TAG_PREFIX: &str = "holochain-moq/v1/";

/// The functions one credential may call.
#[derive(Debug, PartialEq, Eq)]
pub struct Scope {
    /// The grant's tag is [`GRANT_TAG_PREFIX`] plus this name.
    pub name: &'static str,
    pub functions: &'static [&'static str],
}

impl Scope {
    pub fn tag(&self) -> String {
        format!("{GRANT_TAG_PREFIX}{}", self.name)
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

/// Create a credential for `scope` only, by writing its grant to the cell's source chain.
///
/// Not `AdminWebsocket::authorize_signing_credentials`: that gives every program that uses the
/// client library the same tag.
pub async fn issue(
    admin: &AdminWebsocket,
    cell_id: &CellId,
    zome: &str,
    scope: &Scope,
) -> Result<SigningCredentials, ConductorApiError> {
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
    admin
        .grant_zome_call_capability(GrantZomeCallCapabilityPayload {
            cell_id: cell_id.clone(),
            cap_grant: GrantZomeCallCapabilityGrant {
                tag: scope.tag(),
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

    Ok(SigningCredentials {
        signing_agent_key,
        keypair,
        cap_secret: cap_secret.into(),
    })
}

/// A [`ZomeCaller`] that signs each call with the credential of the function's scope. Every scope
/// has its own websocket, because a client connection holds one credential per cell.
pub(crate) struct ScopedCaller {
    config: ConductorConfig,
    cell: &'static CellScopes,
    cell_id: CellId,
    agent: AgentPubKey,
    /// Same order as `cell.scopes`. `None` until the scope is first needed.
    connections: Vec<Mutex<Option<AppWebsocket>>>,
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
        let first = open(&admin, &config, &cell_id, cell.zome, &cell.scopes[0])
            .await
            .map_err(connection_error)?;
        let agent = first.my_pub_key.clone();
        let mut connections: Vec<_> = cell.scopes.iter().map(|_| Mutex::new(None)).collect();
        connections[0] = Mutex::new(Some(first));
        Ok(Self {
            config,
            cell,
            cell_id,
            agent,
            connections,
        })
    }

    /// The connection that may call `fn_name`, opened now if this is the first use of its scope.
    async fn connection(&self, fn_name: &str) -> Result<AppWebsocket, ConductorApiError> {
        let index = self
            .cell
            .scopes
            .iter()
            .position(|s| s.functions.contains(&fn_name))
            .ok_or_else(|| unauthorized(fn_name))?;
        // Held while opening, so that concurrent first calls create one credential.
        let mut slot = self.connections[index].lock().await;
        if let Some(app_ws) = &*slot {
            return Ok(app_ws.clone());
        }
        let admin =
            AdminWebsocket::connect(self.config.admin_addr, Some(self.config.origin.clone()))
                .await?;
        let app_ws = open(
            &admin,
            &self.config,
            &self.cell_id,
            self.cell.zome,
            &self.cell.scopes[index],
        )
        .await?;
        *slot = Some(app_ws.clone());
        Ok(app_ws)
    }
}

#[async_trait]
impl ZomeCaller for ScopedCaller {
    fn local_agent(&self) -> AgentPubKey {
        self.agent.clone()
    }

    async fn prepare(&self, fn_name: &str) -> Result<(), ConductorApiError> {
        self.connection(fn_name).await.map(|_| ())
    }

    async fn call(&self, fn_name: &str, payload: ExternIO) -> Result<ExternIO, ConductorApiError> {
        self.connection(fn_name)
            .await?
            .call_zome(
                ZomeCallTarget::CellId(self.cell_id.clone()),
                self.cell.zome.into(),
                fn_name.into(),
                payload,
            )
            .await
            .map_err(|e| without_secret(fn_name, e))
    }
}

fn unauthorized(fn_name: &str) -> ConductorApiError {
    ConductorApiError::ExternalApiWireError(ExternalApiWireError::ZomeCallUnauthorized(format!(
        "no valid credential for {fn_name}"
    )))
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
) -> Result<AppWebsocket, ConductorApiError> {
    let signer = ClientAgentSigner::default();
    signer.add_credentials(cell_id.clone(), issue(admin, cell_id, zome, scope).await?);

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
    AppWebsocket::connect(
        (Ipv4Addr::LOCALHOST, app_port),
        token,
        signer.into(),
        Some(config.origin.clone()),
    )
    .await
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

//! How this crate reaches the conductor's admin functions: through the helper program that runs
//! Holochain for us (`crates/conductor`), or through an open admin port.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use holo_hash::ActionHash;
use holochain_client::{AdminWebsocket, AllowedOrigins, AppInfo, CellId, ConductorApiError};
use holochain_conductor_api::{
    AdminRequest, AdminResponse, AppAuthenticationTokenIssued, AppInterfaceInfo,
    IssueAppAuthenticationTokenPayload,
};
use holochain_moq_conductor_channel::ConductorProcess;
use holochain_moq_node::DirectoryError;
use holochain_zome_types::capability::AppCapGrantInfo;
use holochain_zome_types::prelude::GrantZomeCallCapabilityPayload;

use crate::connection_error;

/// How long [`Admin::stop`] waits. The helper itself gives Holochain 20 seconds.
const STOP_LIMIT: Duration = Duration::from_secs(25);

type ApiResult<T> = Result<T, ConductorApiError>;

/// Where the admin requests of a connection go.
#[derive(Debug, Clone)]
pub enum Admin {
    /// An open admin port on this computer. It has no password, so every program here can use it:
    /// for tests and development only.
    Port(SocketAddr),
    /// Our own helper program, which nobody else can reach.
    Helper(Arc<ConductorProcess>),
}

impl From<SocketAddr> for Admin {
    fn from(addr: SocketAddr) -> Self {
        Self::Port(addr)
    }
}

impl Admin {
    /// What a program's `--holochain-config` and `--admin` options ask for. With a configuration
    /// this asks for the passphrase and starts Holochain for the apps in `app_ids`; with a port it
    /// only warns.
    pub async fn from_options(
        config: Option<&Path>,
        port: Option<SocketAddr>,
        app_ids: &[String],
    ) -> Result<Self, DirectoryError> {
        match (config, port) {
            (Some(config), _) => ConductorProcess::start_for_application(config, app_ids)
                .await
                .map(|helper| Self::Helper(Arc::new(helper)))
                .map_err(connection_error),
            (None, Some(port)) => {
                tracing::warn!(
                    "--admin is for tests and development: every program on this computer can use \
                     the open admin port. Use --holochain-config instead."
                );
                Ok(Self::Port(port))
            }
            (None, None) => Err(DirectoryError::BackendConnectionFailed(
                "either --holochain-config or --admin is needed".into(),
            )),
        }
    }

    /// Shut down the Holochain that [`Self::from_options`] started, and wait for it. Call this after
    /// closing every directory. A conductor behind a port keeps running.
    pub async fn stop(&self) {
        let Self::Helper(helper) = self else {
            return;
        };
        match tokio::time::timeout(STOP_LIMIT, helper.stop()).await {
            Ok(Ok(status)) if status.success() => {}
            Ok(Ok(status)) => tracing::warn!("Holochain ended with an error: {status}"),
            Ok(Err(e)) => tracing::warn!("could not stop Holochain: {e}"),
            Err(_) => tracing::warn!("gave up waiting for Holochain after {STOP_LIMIT:?}"),
        }
    }

    pub(crate) async fn connect(&self, origin: &str) -> ApiResult<Arc<dyn AdminApi>> {
        Ok(match self {
            Self::Port(addr) => {
                Arc::new(AdminWebsocket::connect(*addr, Some(origin.to_string())).await?)
            }
            Self::Helper(helper) => helper.clone(),
        })
    }
}

/// The admin functions that this crate uses. The helper accepts exactly these (`is_allowed` in
/// `crates/conductor`).
#[async_trait]
pub trait AdminApi: Send + Sync {
    async fn list_apps(&self) -> ApiResult<Vec<AppInfo>>;
    async fn list_capability_grants(&self, app_id: String) -> ApiResult<AppCapGrantInfo>;
    async fn grant_zome_call_capability(
        &self,
        payload: GrantZomeCallCapabilityPayload,
    ) -> ApiResult<ActionHash>;
    async fn revoke_zome_call_capability(
        &self,
        cell_id: CellId,
        action_hash: ActionHash,
    ) -> ApiResult<()>;
    async fn list_app_interfaces(&self) -> ApiResult<Vec<AppInterfaceInfo>>;
    /// On a port that the system chooses.
    async fn attach_app_interface(&self, origins: AllowedOrigins, app_id: String) -> ApiResult<u16>;
    async fn issue_app_auth_token(
        &self,
        payload: IssueAppAuthenticationTokenPayload,
    ) -> ApiResult<AppAuthenticationTokenIssued>;
}

// `AdminWebsocket::name(self, ..)` is the client's own function, not the one of this trait.
#[async_trait]
impl AdminApi for AdminWebsocket {
    async fn list_apps(&self) -> ApiResult<Vec<AppInfo>> {
        AdminWebsocket::list_apps(self, None).await
    }

    async fn list_capability_grants(&self, app_id: String) -> ApiResult<AppCapGrantInfo> {
        AdminWebsocket::list_capability_grants(self, app_id, false).await
    }

    async fn grant_zome_call_capability(
        &self,
        payload: GrantZomeCallCapabilityPayload,
    ) -> ApiResult<ActionHash> {
        AdminWebsocket::grant_zome_call_capability(self, payload).await
    }

    async fn revoke_zome_call_capability(
        &self,
        cell_id: CellId,
        action_hash: ActionHash,
    ) -> ApiResult<()> {
        AdminWebsocket::revoke_zome_call_capability(self, cell_id, action_hash).await
    }

    async fn list_app_interfaces(&self) -> ApiResult<Vec<AppInterfaceInfo>> {
        AdminWebsocket::list_app_interfaces(self).await
    }

    async fn attach_app_interface(
        &self,
        origins: AllowedOrigins,
        app_id: String,
    ) -> ApiResult<u16> {
        AdminWebsocket::attach_app_interface(self, 0, None, origins, Some(app_id)).await
    }

    async fn issue_app_auth_token(
        &self,
        payload: IssueAppAuthenticationTokenPayload,
    ) -> ApiResult<AppAuthenticationTokenIssued> {
        AdminWebsocket::issue_app_auth_token(self, payload).await
    }
}

/// Send a request to the helper. An error answer becomes the error that the client library returns.
async fn ask(helper: &ConductorProcess, request: AdminRequest) -> ApiResult<AdminResponse> {
    match helper.request(&request).await {
        Ok(AdminResponse::Error(e)) => Err(ConductorApiError::ExternalApiWireError(e)),
        Ok(answer) => Ok(answer),
        Err(e) => Err(std::io::Error::other(e).into()),
    }
}

/// The answer belongs to another request. Its content may be secret, so it is not repeated.
fn unexpected(request: &str) -> ConductorApiError {
    std::io::Error::other(format!("unexpected answer to {request}")).into()
}

#[async_trait]
impl AdminApi for ConductorProcess {
    async fn list_apps(&self) -> ApiResult<Vec<AppInfo>> {
        let request = AdminRequest::ListApps {
            status_filter: None,
        };
        match ask(self, request).await? {
            AdminResponse::AppsListed(apps) => Ok(apps),
            _ => Err(unexpected("ListApps")),
        }
    }

    async fn list_capability_grants(&self, app_id: String) -> ApiResult<AppCapGrantInfo> {
        let request = AdminRequest::ListCapabilityGrants {
            installed_app_id: app_id,
            include_revoked: false,
        };
        match ask(self, request).await? {
            AdminResponse::CapabilityGrantsInfo(info) => Ok(info),
            _ => Err(unexpected("ListCapabilityGrants")),
        }
    }

    async fn grant_zome_call_capability(
        &self,
        payload: GrantZomeCallCapabilityPayload,
    ) -> ApiResult<ActionHash> {
        let request = AdminRequest::GrantZomeCallCapability(Box::new(payload));
        match ask(self, request).await? {
            AdminResponse::ZomeCallCapabilityGranted(hash) => Ok(hash),
            _ => Err(unexpected("GrantZomeCallCapability")),
        }
    }

    async fn revoke_zome_call_capability(
        &self,
        cell_id: CellId,
        action_hash: ActionHash,
    ) -> ApiResult<()> {
        let request = AdminRequest::RevokeZomeCallCapability {
            action_hash,
            cell_id,
        };
        match ask(self, request).await? {
            AdminResponse::ZomeCallCapabilityRevoked => Ok(()),
            _ => Err(unexpected("RevokeZomeCallCapability")),
        }
    }

    async fn list_app_interfaces(&self) -> ApiResult<Vec<AppInterfaceInfo>> {
        match ask(self, AdminRequest::ListAppInterfaces).await? {
            AdminResponse::AppInterfacesListed(interfaces) => Ok(interfaces),
            _ => Err(unexpected("ListAppInterfaces")),
        }
    }

    async fn attach_app_interface(
        &self,
        origins: AllowedOrigins,
        app_id: String,
    ) -> ApiResult<u16> {
        let request = AdminRequest::AttachAppInterface {
            port: None,
            danger_bind_addr: None,
            allowed_origins: origins,
            installed_app_id: Some(app_id),
        };
        match ask(self, request).await? {
            AdminResponse::AppInterfaceAttached { port } => Ok(port),
            _ => Err(unexpected("AttachAppInterface")),
        }
    }

    async fn issue_app_auth_token(
        &self,
        payload: IssueAppAuthenticationTokenPayload,
    ) -> ApiResult<AppAuthenticationTokenIssued> {
        match ask(self, AdminRequest::IssueAppAuthenticationToken(payload)).await? {
            AdminResponse::AppAuthenticationTokenIssued(issued) => Ok(issued),
            _ => Err(unexpected("IssueAppAuthenticationToken")),
        }
    }
}

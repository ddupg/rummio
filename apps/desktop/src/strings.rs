//! English desktop copy. Keep user-supplied names and object keys verbatim.

pub const ACCESS_KEY_ID: &str = "Access key ID";
pub const ACCOUNT: &str = "Account";
pub const ACCOUNT_NAME: &str = "Account name";
pub const ACCOUNT_SETTINGS: &str = "Account settings";
pub const ADD_ACCOUNT: &str = "Add account";
pub const ADD_AND_OPEN: &str = "Add and open";
pub const ADD_BUCKET: &str = "Add bucket";
pub const ADD_CLOUD_ACCOUNT: &str = "Add cloud account";
pub const S3_COMPATIBLE: &str = "S3-compatible";
pub const SIGNING_REGION: &str = "Signing region";
pub const INVALID_SIGNING_REGION: &str =
    "Enter a signing region using letters, digits, hyphens, underscores or dots.";
pub const INVALID_HTTPS_ENDPOINT: &str =
    "Enter an HTTPS endpoint without a bucket, path or credentials.";
pub const AMAZON_S3: &str = "Amazon S3";
pub const AUTO: &str = "Auto";
pub const AUTO_DISCOVERY: &str = "Discover buckets automatically";
pub const BACK: &str = "Back  ⌘[";
pub const BUCKET: &str = "Bucket";
pub const BUCKET_HINT: &str = "e.g. my-bucket";
pub const BUCKET_NAME: &str = "Bucket name";
pub const BUCKET_NOT_ADDED: &str = "Add this bucket to a region first.";
pub const BUCKET_REGION_MISMATCH: &str = "This bucket belongs to another region.";
pub const CANCEL: &str = "Cancel";
pub const CLOSE: &str = "Close";
pub const CLOSE_TAB: &str = "Close tab";
pub const CLOUD_ACCOUNTS: &str = "Cloud accounts";
pub const COPY_KEY: &str = "Copy key";
pub const COPY_URI: &str = "Copy URI";
pub const CURRENT_LOCATION: &str = "Current location";
pub const CUSTOM: &str = "Custom";
pub const DISCOVERY_DISABLED: &str = "Automatic discovery is off";
pub const DISCOVERY_HINT: &str = "Manually added buckets stay visible.";
pub const DUPLICATE_NAME: &str = "This account name is already in use.";
pub const EDIT_LOCATION: &str = "Edit location  ⌘L";
pub const EMPTY_FOLDER: &str = "Empty folder";
pub const ENABLED_REGIONS: &str = "Enabled regions";
pub const ENDPOINT: &str = "Endpoint";
pub const ENDPOINT_HINT: &str = "e.g. storage.example.com";
pub const FAVORITES: &str = "Favorites";
pub const FILE: &str = "File";
pub const FILTER_FOLDER: &str = "Filter folder  ⌘F";
pub const FILTER_THIS_FOLDER: &str = "Filter this folder";
pub const FOLDER: &str = "Folder";
pub const FORWARD: &str = "Forward  ⌘]";
pub const HIDE_INSPECTOR: &str = "Hide inspector";
pub const HIDE_SIDEBAR: &str = "Hide sidebar";
pub const INSPECTOR: &str = "Inspector";
pub const INVALID_BUCKET: &str = "Enter a bucket name without a scheme or path.";
pub const INVALID_ENDPOINT: &str = "Enter an endpoint without credentials or spaces.";
pub const INVALID_URI: &str = "Invalid URI";
pub const KEY: &str = "Key";
pub const LOCATION: &str = "Location";
pub const MANUAL_HINT: &str = "Open an existing bucket without listing the account.";
pub const MISSING_NAME: &str = "Enter an account name.";
pub const MISSING_REGION: &str = "Select at least one region.";
pub const MODIFIED: &str = "Modified";
pub const NAME: &str = "Name";
pub const NAME_HINT: &str = "e.g. Research";
pub const NETWORK: &str = "Network";
pub const NEW_TAB: &str = "New tab  ⌘T";
pub const NO_BUCKETS_FOUND: &str = "No buckets found";
pub const NO_MATCHES: &str = "No matches";
pub const OBJECT_DETAILS: &str = "Object details";
pub const OPEN: &str = "Open";
pub const PATH_HINT: &str = "Bucket / Prefix";
pub const PREFIX: &str = "Prefix";
#[cfg(feature = "parquet")]
pub const PREVIEW: &str = "Preview";
pub const PRIVATE: &str = "Private";
pub const PROVIDER_LOCKED: &str = "The provider cannot be changed.";
pub const PUBLIC: &str = "Public";
pub const QUIT_RUMMIO: &str = "Quit Rummio";
pub const REFRESH: &str = "Refresh  ⌘R";
pub const REGION: &str = "Region";
pub const REGION_DISABLED: &str = "Enable this region first.";
pub const REGION_SETTINGS: &str = "Region settings";
pub const RETRY: &str = "Retry";
pub const ROOT: &str = "(root)";
pub const SAVE_CHANGES: &str = "Save changes";
pub const SECRET_ACCESS_KEY: &str = "Secret access key";
pub const SHOW_SIDEBAR: &str = "Show sidebar";
pub const SIZE: &str = "Size";
pub const SPLIT_VIEW: &str = "Split view  ⌘D";
pub const TABLES: &str = "Tables";
pub const TOGGLE_APPEARANCE: &str = "Toggle appearance";
pub const TOGGLE_FAVORITE: &str = "Toggle favorite";
pub const TOGGLE_INSPECTOR: &str = "Toggle inspector  ⌘I";
pub const TYPE: &str = "Type";
pub const UNKNOWN_REGION: &str = "Unknown region.";
pub const VOLCENGINE_TOS: &str = "Volcengine TOS";

pub fn selection(count: usize, selected: bool) -> String {
    let noun = if count == 1 { "item" } else { "items" };
    let suffix = if selected { "   ·   1 selected" } else { "" };
    format!("{count} {noun}{suffix}")
}

pub const USE_SESSION_TOKEN: &str = "Use a session token";
pub const SESSION_TOKEN: &str = "Session token";
pub const TOKEN_REQUIRED: &str = "Enter a session token or uncheck “Use a session token”.";
pub const REPLACE_CREDENTIALS: &str = "Replace credentials";
pub const KEEP_CREDENTIALS: &str = "Keep current credentials";
pub const COPY_ACCESS_KEY_ID: &str = "Copy access key ID";
pub const LOADING_KEY: &str = "Loading access key ID…";
pub const KEYCHAIN_HINT: &str = "Key IDs are visible. Secret keys and tokens are encrypted.";
pub const STATE_UNAVAILABLE: &str = "Account storage is unavailable.";
pub const SAVING: &str = "Saving…";
pub const LOADING: &str = "Loading…  Cancel  Esc";
pub const CANCELLED: &str = "Listing cancelled";

pub const START_PREFIX: &str = "Starting prefix (optional)";
pub const REFRESH_BUCKETS: &str = "Refresh buckets";
pub const FETCH_PROPERTIES: &str = "Load properties";
pub const FETCHING: &str = "Loading…";
pub const CONTENT_TYPE: &str = "Content type";
pub const VERSION: &str = "Version";
pub const ETAG: &str = "ETag";
pub const MISSING_FAVORITE: &str =
    "A favorite needs its original account. Add the account and save the location again.";
pub const AMBIGUOUS_PATH: &str = "This path cannot be opened without changing the key.";
pub const DISCOVERY_FAILED: &str = "Could not list buckets";

pub const NEXT_PAGE: &str = "Next page →";
pub const AGENT_NAME: &str = "Agent name";
pub const AGENT_ACCESS: &str = "Agent access";
pub const COPY_LAUNCHER: &str = "Grant & copy config";
pub const REVOKE: &str = "Revoke";
pub const CHOOSE_SCOPE: &str = "Open a cloud folder to grant read-only access.";
pub const AGENT_HINT: &str =
    "This agent can read the folder and its subfolders. Keep the copied MCP configuration private.";
pub const GRANT_CREATED: &str = "MCP configuration copied. Keep it private.";
pub const GRANT_EXPIRED: &str = "Expired";
pub const MCP_PATH: &str = "Could not locate the Rummio executable.";

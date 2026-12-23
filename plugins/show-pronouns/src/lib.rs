use std::{
    cell::RefCell,
    collections::{
        HashMap,
        HashSet,
        VecDeque,
    },
};

use sunbird::plugin::{
    discord::{
        get,
        observe,
        Interceptor,
        Method,
        Request,
        Route,
    },
    entities::Body,
    gateway::{
        Filter,
        Payload,
        Subscription,
        subscribe,
    },
    host::{
        current_user,
        defer,
        now,
        sleep,
    },
    json::{
        Kind as JsonKind,
        Value,
    },
    log::{
        Level,
        write,
    },
    storage,
    ui::{
        decorate,
        Decorator,
        Piece,
        Rendered,
    },
};

use sunbird_sdk::{
    Api,
    Decoration,
    Event,
};

const CACHE_KEY: &str = "show-pronouns-cache:global-v1";
const CACHE_LIMIT: usize = 5_000;
const POSITIVE_TTL_MS: u64 = 7 * 24 * 60 * 60 * 1_000;
const EMPTY_TTL_MS: u64 = 12 * 60 * 60 * 1_000;
const PRONOUN_COLOR: u32 = 0xFF949BA4;

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Choice)]
enum PronounFormat {
    #[choice(value = "written", label = "As written")]
    Written,

    #[choice(value = "lowercase", label = "lowercase")]
    Lowercase,
}

#[derive(sunbird_sdk::Settings)]
struct Options {
    #[setting(
        key = "format",
        title = "Pronoun format",
        description = "Preserve the capitalization entered by the user or display pronouns in lowercase.",
        default = PronounFormat::Written
    )]
    format: PronounFormat,

    #[setting(
        key = "showSelf",
        title = "Show my own pronouns",
        description = "Also display your pronouns next to your own name when a profile response can be safely attributed to your account.",
        default = true
    )]
    show_self: bool,

    #[setting(
        key = "fetchProfiles",
        title = "Observe profiles Discord loads",
        description = "Cache pronouns from numeric-user profile responses Discord requests itself. Responses for /users/@me/profile are skipped because their originating account cannot be reliably identified after an account switch. This setting sends no requests of its own.",
        default = false
    )]
    fetch_profiles: bool,

    #[setting(
        key = "loadProfiles",
        title = "Load pronouns in chat",
        description = "Ask Discord for the pronouns of people whose messages you see, without opening their profiles. One person at a time, and each is remembered for days.",
        default = true
    )]
    load_profiles: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Tag)]
enum Hook {
    Ready,
    Profile,
    AuthorName,
    /// Asks for the profiles that are waiting.
    Load,
}

/// Between two profile requests.
const PACE_MS: u32 = 1_500;
/// People waiting to be asked about. Scrolling past more drops the oldest, who
/// wait again when they are drawn again.
const WAITING: usize = 40;
/// How long to leave Discord alone after it says to slow down, unless it names
/// a longer time.
const REST_MS: u32 = 60_000;

#[derive(Clone)]
struct Entry {
    text: String,
    fetched_at: u64,
    expires_at: u64,
}

#[derive(Clone, sunbird_sdk::FromJson, sunbird_sdk::ToJson)]
struct StoredEntry {
    user_id: String,
    text: String,
    fetched_at: u64,
    expires_at: u64,
}

#[derive(Default)]
struct State {
    account_id: Option<u64>,
    cache: HashMap<u64, Entry>,

    /// Who to ask about, the one drawn last at the end.
    waiting: VecDeque<u64>,
    /// Whether `load_waiting` runs.
    loading: bool,
    /// People whose profile did not load, until a restart.
    failed: HashSet<u64>,

    decorator: Option<Decorator>,
    _subscriptions: Vec<Subscription>,
    _observers: Vec<Interceptor>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn log(level: Level, message: &str) {
    write(level, &format!("show-pronouns: {message}"));
}

fn invalidate(user_id: Option<u64>) {
    STATE.with_borrow(|state| {
        if let Some(decorator) = state.decorator.as_ref() {
            decorator.invalidate(user_id);
        }
    });
}

/// Pronouns belong to the profile owner, not the account viewing the profile.
///
/// This prevents profile data from being associated with the wrong account.
fn normalize(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect()
}

/// Removes the oldest entries until the cache is within its limit.
///
/// Returns the IDs of all evicted users. Callers must invalidate their
/// decorations after releasing the mutable STATE borrow.
fn trim_cache(state: &mut State) -> Vec<u64> {
    let mut evicted = Vec::new();

    while state.cache.len() > CACHE_LIMIT {
        let oldest_id = state
            .cache
            .iter()
            .min_by_key(|(_, entry)| entry.fetched_at)
            .map(|(user_id, _)| *user_id);

        let Some(oldest_id) = oldest_id else {
            break;
        };

        state.cache.remove(&oldest_id);
        evicted.push(oldest_id);
    }

    evicted
}

fn save_cache() {
    let json = STATE.with_borrow(|state| {
        let time = now();

        let rows = state
            .cache
            .iter()
            .filter(|(_, entry)| entry.expires_at > time)
            .map(|(user_id, entry)| StoredEntry {
                user_id: user_id.to_string(),
                text: entry.text.clone(),
                fetched_at: entry.fetched_at,
                expires_at: entry.expires_at,
            })
            .collect::<Vec<_>>();

        rows.to_json()
    });

    if let Err(error) = storage::set(CACHE_KEY, &json) {
        log(
            Level::Warn,
            &format!("could not save the pronoun cache: {}", error.name()),
        );
    }
}

fn load_cache() {
    let Some(json) = storage::get(CACHE_KEY) else {
        return;
    };

    let Some(rows) = Vec::<StoredEntry>::parse(&json) else {
        log(
            Level::Warn,
            "saved pronoun cache could not be parsed; starting with an empty cache",
        );
        return;
    };

    let time = now();

    STATE.with_borrow_mut(|state| {
        for row in rows {
            let Ok(user_id) = row.user_id.parse::<u64>() else {
                continue;
            };

            if row.fetched_at == 0
                || row.expires_at <= time
                || row.expires_at <= row.fetched_at
            {
                continue;
            }

            state.cache.insert(user_id, Entry {
                text: normalize(&row.text),
                fetched_at: row.fetched_at,
                expires_at: row.expires_at,
            });
        }

        // There is no decorator to invalidate yet during initialization.
        let _ = trim_cache(state);
    });
}

fn set_account(account_id: Option<u64>) {
    let changed = STATE.with_borrow_mut(|state| {
        if state.account_id == account_id {
            return false;
        }

        state.account_id = account_id;
        true
    });

    if changed {
        // The global profile cache is deliberately preserved.
        // Only author decorations need to be redrawn.
        invalidate(None);
    }
}

fn cached(user_id: u64) -> Option<Entry> {
    let time = now();

    STATE.with_borrow_mut(|state| {
        let expired = state
            .cache
            .get(&user_id)
            .is_some_and(|entry| entry.expires_at <= time);

        if expired {
            state.cache.remove(&user_id);
            return None;
        }

        state.cache.get(&user_id).cloned()
    })
}

fn pronouns_from_json(profile: &Value) -> Option<String> {
    let user_profile = profile.get("user_profile")?;

    match user_profile.kind() {
        JsonKind::Null => Some(String::new()),

        JsonKind::Object => match user_profile.get("pronouns") {
            None => Some(String::new()),

            Some(value) => match value.kind() {
                JsonKind::Null => Some(String::new()),

                JsonKind::Text => value.text().map(|text| text.to_owned()),

                _ => None,
            },
        },

        _ => None,
    }
}

/// Checks whether a request targets the special @me profile endpoint.
fn is_me_profile_request(request: &Request) -> bool {
    let path = request
        .path
        .split(['?', '#'])
        .next()
        .unwrap_or(&request.path);

    path == "/users/@me/profile"
}

/// Identifies a profile owner from a numeric user ID in the request path.
///
/// IMPORTANT:
/// The host resolves Request.user for an @me endpoint using the active
/// account at response interception time. It does not guarantee that this
/// is the account that originally sent the request.
///
/// The read-only response observer has no request-start callback with which
/// to reliably establish the originating account. Therefore, @me responses
/// are deliberately skipped instead of risking cross-account cache entries.
fn profile_id_from_request(request: &Request) -> Option<u64> {
    let path = request
        .path
        .split(['?', '#'])
        .next()
        .unwrap_or(&request.path);

    let rest = path.strip_prefix("/users/")?;
    let (id, suffix) = rest.split_once('/')?;

    if suffix != "profile" || id == "@me" {
        return None;
    }

    id.parse::<u64>().ok()
}

fn store_pronouns(user_id: u64, raw_text: &str) {
    let text = normalize(raw_text);
    let time = now();

    let ttl = if text.is_empty() {
        EMPTY_TTL_MS
    } else {
        POSITIVE_TTL_MS
    };

    let (changed, evicted_ids) = STATE.with_borrow_mut(|state| {
        let changed = state
            .cache
            .get(&user_id)
            .is_none_or(|entry| entry.text != text);

        state.cache.insert(user_id, Entry {
            text,
            fetched_at: time,
            expires_at: time.saturating_add(ttl),
        });

        // Eviction happens inside the borrow, but invalidation must happen
        // outside it because invalidate() borrows STATE again.
        let evicted_ids = trim_cache(state);

        (changed, evicted_ids)
    });

    // Redraw authors whose cache entries were evicted.
    for evicted_id in evicted_ids {
        if evicted_id != user_id {
            invalidate(Some(evicted_id));
        }
    }

    // Redraw the author whose pronouns were inserted or changed.
    if changed {
        invalidate(Some(user_id));
    }

    save_cache();
}

/// Has `user_id`'s profile asked for, unless it is or failed already.
fn want(user_id: u64) {
    let start = STATE.with_borrow_mut(|state| {
        if state.failed.contains(&user_id) {
            return false;
        }

        state.waiting.retain(|waiting| *waiting != user_id);
        state.waiting.push_back(user_id);

        while state.waiting.len() > WAITING {
            state.waiting.pop_front();
        }

        !state.loading
    });

    if start {
        defer(Hook::Load.into(), user_id);
    }
}

/// Asks for the waiting profiles one at a time, the person drawn last first.
async fn load_waiting() {
    if STATE.with_borrow_mut(|state| std::mem::replace(&mut state.loading, true)) {
        return;
    }

    while Options::load().load_profiles {
        let Some(user_id) = STATE.with_borrow_mut(|state| state.waiting.pop_back()) else {
            break;
        };

        // Discord may have loaded the profile itself meanwhile.
        if cached(user_id).is_some() {
            continue;
        }

        let path = format!(
            "/users/{user_id}/profile?with_mutual_guilds=false&with_mutual_friends=false"
        );

        let mut pause = PACE_MS;
        match get(path).await {
            Ok(response) if (200..300).contains(&response.status) => {
                match Value::parse(&response.body)
                    .and_then(|profile| pronouns_from_json(&profile))
                {
                    Some(pronouns) => store_pronouns(user_id, &pronouns),
                    None => {
                        STATE.with_borrow_mut(|state| state.failed.insert(user_id));
                    },
                }
            },

            Ok(response) if response.status == 429 => {
                let asked = Value::parse(&response.body)
                    .and_then(|body| body.get("retry_after")?.number())
                    .unwrap_or(0.0);
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "clamped to half an hour"
                )]
                let asked = (asked.clamp(0.0, 1_800.0) * 1_000.0) as u32;
                pause = asked.max(REST_MS);
                STATE.with_borrow_mut(|state| state.waiting.push_back(user_id));
                log(Level::Warn, "Discord asked to slow down, waiting");
            },

            // Bots, and people Discord won't show a profile of.
            Ok(response) if (400..500).contains(&response.status) => {
                STATE.with_borrow_mut(|state| state.failed.insert(user_id));
            },

            // Offline or Discord's own trouble. The next draw asks again.
            Ok(_) | Err(_) => {},
        }

        sleep(pause).await;
    }

    STATE.with_borrow_mut(|state| {
        state.loading = false;
        state.waiting.clear();
    });
}

fn render_author(user_id: u64) -> Option<Rendered> {
    let options = Options::load();

    // Respect the option that hides the signed-in user's pronouns.
    if !options.show_self
        && STATE.with_borrow(|state| state.account_id == Some(user_id))
    {
        return None;
    }

    let Some(entry) = cached(user_id) else {
        if options.load_profiles {
            want(user_id);
        }
        return None;
    };

    if entry.text.is_empty() {
        return None;
    }

    let pronouns = match options.format {
        PronounFormat::Written => entry.text,

        PronounFormat::Lowercase => entry.text.to_lowercase(),
    };

    Some(Rendered {
        pieces: vec![Piece {
            text: format!("• {pronouns}"),
            color: Some(PRONOUN_COLOR),
            icons: Vec::new(),
        }],
        tint: None,
    })
}

struct ShowPronouns;

#[sunbird_sdk::plugin(
    tags: Hook,
    settings: Options,
    grants: [gateway, discord_read],
    description: "Shows people's pronouns next to their name in chat",
    version: "0.4.0",
    author: "Toxin.Zero",
)]
impl Plugin for ShowPronouns {
    async fn init() -> Result<(), String> {
        // Restore cached profiles.
        load_cache();

        let all = Filter {
            channel: None,
            guild: None,
            author: None,
        };

        // READY initializes the active account where the gateway reports it.
        // Desktop account switches are handled separately by account_switched.
        let subscriptions = vec![
            subscribe(Hook::Ready.into(), Event::Ready.name(), all)?,
        ];

        // Observe Discord's own GET profile requests.
        // This does not send any requests or modify their responses.
        let profile_observer = observe(
            Hook::Profile.into(),
            &Route {
                method: Some(Method::Get),
                endpoint: Api::Profile.into(),
            },
        );

        // Add pronouns next to message author names.
        let decorator = decorate(
            Hook::AuthorName.into(),
            Decoration::AuthorName.name(),
            0,
        )
        .map_err(|error| error.name().to_owned())?;

        STATE.with_borrow_mut(|state| {
            state._subscriptions = subscriptions;
            state._observers = vec![profile_observer];
            state.decorator = Some(decorator);
        });

        // Initialize the active account.
        set_account(current_user());

        Ok(())
    }

    fn render(tag: Hook, id: u64) -> Option<Rendered> {
        if tag != Hook::AuthorName {
            return None;
        }

        render_author(id)
    }

    async fn gateway_event(tag: Hook, payload: &Payload) {
        if tag != Hook::Ready {
            return;
        }

        let json = payload.json();

        let account_id = json
            .get("user")
            .and_then(|user| user.get("id"))
            .and_then(|id| id.text())
            .and_then(|id| id.parse::<u64>().ok())
            .or_else(current_user);

        set_account(account_id);
    }

    async fn deferred(tag: Hook, _id: u64) {
        if tag == Hook::Load {
            load_waiting().await;
        }
    }

    /// Desktop account switches do not send READY.
    ///
    /// The SDK's account-handler export supplies the account that has
    /// come to the foreground. Update the active account without clearing
    /// the shared profile cache.
    async fn account_switched(user: u64) {
        set_account(Some(user));
    }

    async fn discord_response(
        tag: Hook,
        request: Request,
        status: u16,
        body: &Body,
    ) {
        if tag != Hook::Profile || !Options::load().fetch_profiles {
            return;
        }

        // A 429 is not cached, but it must not prevent later successful
        // responses from being stored.
        if status == 429 {
            log(
                Level::Debug,
                "Discord returned HTTP 429 for an observed profile request",
            );
            return;
        }

        // Only successful profile responses can populate the cache.
        if !(200..300).contains(&status) {
            return;
        }

        let Some(user_id) = profile_id_from_request(&request) else {
            if is_me_profile_request(&request) {
                log(
                    Level::Debug,
                    "skipping /users/@me/profile response because its originating account cannot be identified safely",
                );
            } else {
                log(
                    Level::Debug,
                    "could not identify the owner of an observed profile response",
                );
            }

            return;
        };

        let Some(profile) = body.json() else {
            log(
                Level::Debug,
                "profile response could not be decoded; it was not cached",
            );
            return;
        };

        let Some(pronouns) = pronouns_from_json(&profile) else {
            log(
                Level::Debug,
                &format!(
                    "profile response for {user_id} contained an invalid pronouns field; it was not cached"
                ),
            );
            return;
        };

        // Store by the numeric profile owner ID.
        // @me responses are skipped because the host resolves Request.user
        // at response interception time, which may be after an account switch.
        store_pronouns(user_id, &pronouns);
    }

    async fn setting_changed(_key: OptionsKey, _options: Options) {
        // Redraw author names when display settings change.
        invalidate(None);
    }
}

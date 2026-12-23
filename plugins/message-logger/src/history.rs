//! Disk history is independent of the bounded set of messages currently in
//! memory.

use sunbird::plugin::{
   database::{
      self,
      Statement,
      Value,
   },
   json,
};

use super::*;

const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS history (
   account TEXT NOT NULL, id TEXT NOT NULL, channel TEXT, at INTEGER NOT NULL,
   deleted INTEGER NOT NULL, entry TEXT NOT NULL, PRIMARY KEY(account,id)
) WITHOUT ROWID";

fn number(n: u64) -> Value {
   Value::Integer(i64::try_from(n).unwrap_or(i64::MAX))
}

// Fixed width so ranges sort by unsigned snowflake even above i64::MAX.
fn key(id: u64) -> Value {
   Value::Text(format!("{id:020}"))
}

fn statement(sql: &str, args: Vec<Value>) -> Statement {
   Statement {
      sql: sql.to_owned(),
      args,
   }
}

fn put(account: u64, id: u64, entry: &Entry, migrate: bool) -> Statement {
   let conflict = if migrate { "IGNORE" } else { "REPLACE" };
   statement(
      &format!(
         "INSERT OR {conflict} INTO history(account,id,channel,at,deleted,entry) \
          VALUES(?,?,?,?,?,?)"
      ),
      vec![
         key(account),
         key(id),
         entry.channel.map_or(Value::Null, key),
         number(last_at(entry)),
         Value::Integer(i64::from(entry.deleted_at.is_some())),
         Value::Text(entry.to_json()),
      ],
   )
}

fn legacy_keys() -> impl Iterator<Item = (String, u64)> {
   storage::keys().into_iter().filter_map(|name| {
      let account = name.strip_prefix(SAVED)?.parse().ok()?;
      Some((name, account))
   })
}

async fn migrate(name: &str, account: u64) -> Result<(), String> {
   let text = storage::get(name).ok_or("could not read saved history")?;
   let list = json::Value::parse(&text)
      .filter(|v| v.kind() == json::Kind::Array)
      .ok_or("invalid saved history")?;
   let mut writes = Vec::new();
   for row in list.items() {
      let id = row
         .get("id")
         .and_then(|v| v.unsigned())
         .ok_or("invalid saved message id")?;
      let changes = row
         .get("changes")
         .filter(|v| v.kind() == json::Kind::Array)
         .ok_or("invalid saved edits")?
         .items()
         .len();
      let attachments = row
         .get("attachments")
         .filter(|v| v.kind() == json::Kind::Array)
         .ok_or("invalid saved attachments")?
         .items()
         .len();
      let entry = Entry::from_json(row).ok_or("invalid saved message")?;
      if entry.changes.len() != changes
         || entry.attachments.len() != attachments
         || !has_history(&entry)
      {
         return Err("incomplete saved history".into());
      }
      writes.push(put(account, id, &entry, true));
   }
   // A restart between commit and the JSON writer finishing can repeat this
   // import.
   database::transaction(writes).await?;
   storage::delete(name);
   Ok(())
}

pub(super) async fn init(options: &Options) -> Result<(), String> {
   database::transaction(vec![
      statement(SCHEMA, vec![]),
      statement(
         "CREATE INDEX IF NOT EXISTS history_age ON history(at)",
         vec![],
      ),
      statement(
         "CREATE INDEX IF NOT EXISTS history_chat ON history(account,channel,deleted,id)",
         vec![],
      ),
   ])
   .await?;
   ENABLED.set(options.keep_across_restarts);
   if options.keep_across_restarts {
      for (name, account) in legacy_keys() {
         if let Err(err) = migrate(&name, account).await {
            write(
               Level::Warn,
               &format!("History import failed, original retained: {err}"),
            );
            toast("Some saved history could not be imported. The original was kept.");
         }
      }
      database::execute("DELETE FROM history WHERE at < ?".into(), vec![number(
         cutoff(options),
      )])
      .await?;
   } else {
      database::execute("DELETE FROM history".into(), vec![]).await?;
      for (name, _) in legacy_keys() {
         storage::delete(&name);
      }
   }
   Ok(())
}

#[derive(Default)]
struct Pending {
   // A read requested by several decorations only needs to run once.
   reads:      HashSet<u64>,
   dirty:      HashSet<u64>,
   commands:   Vec<Statement>,
   running:    bool,
   generation: u64,
}

thread_local! {
   static ENABLED: Flag<bool> = const { Flag::new(false) };
   static PENDING: RefCell<Pending> = RefCell::new(Pending::default());
}

fn queue(change: impl FnOnce(&mut Pending)) {
   PENDING.with_borrow_mut(|pending| {
      change(pending);
      if !pending.running {
         pending.running = true;
         defer(Hook::Persist.into(), 0);
      }
   });
}

pub(super) fn changed(id: u64) {
   if ENABLED.get() {
      queue(|pending| {
         pending.dirty.insert(id);
      });
   }
}

pub(super) fn request(id: u64) {
   if ENABLED.get() && STATE.with_borrow(|s| s.account.is_some() && !s.checked.contains(&id)) {
      queue(|pending| {
         pending.reads.insert(id);
      });
   }
}

fn collect(pending: &mut Pending) {
   if pending.dirty.is_empty() {
      return;
   }
   let options = Options::load();
   let oldest = cutoff(&options);
   STATE.with_borrow(|state| {
      let Some(account) = state.account else { return };
      for id in pending.dirty.drain() {
         if let Some(entry) = state.seen.get(&id).filter(|entry| {
            has_history(entry)
               && last_at(entry) >= oldest
               && !excluded_entry(&options, entry, state.account)
         }) {
            pending.commands.push(put(account, id, entry, false));
         } else {
            pending.commands.push(statement(
               "DELETE FROM history WHERE account=? AND id=?",
               vec![key(account), key(id)],
            ));
         }
      }
   });
}

pub(super) fn switch_account() {
   PENDING.with_borrow_mut(|pending| {
      collect(pending);
      pending.reads.clear();
      pending.generation += 1;
   });
}

pub(super) fn clear() {
   queue(|pending| {
      pending.generation += 1;
      pending.dirty.clear();
      pending.reads.clear();
      pending.commands.clear();
      pending
         .commands
         .push(statement("DELETE FROM history", vec![]));
   });
   for (name, _) in legacy_keys() {
      storage::delete(&name);
   }
}

pub(super) fn clear_chat(channel: u64) {
   if ENABLED.get()
      && let Some(account) = STATE.with_borrow(|s| s.account)
   {
      queue(|pending| {
         pending.generation += 1;
         collect(pending);
         pending.commands.push(statement(
            "DELETE FROM history WHERE account=? AND channel=?",
            vec![key(account), key(channel)],
         ));
      });
   }
}

pub(super) fn enabled(on: bool) {
   ENABLED.set(on);
   if on {
      queue(|pending| {
         STATE.with_borrow(|s| {
            pending.dirty.extend(
               s.seen
                  .iter()
                  .filter(|(_, e)| has_history(e))
                  .map(|(&id, _)| id),
            )
         });
      });
   } else {
      clear();
   }
}

pub(super) fn prune() {
   let oldest = cutoff(&Options::load());
   if ENABLED.get() && oldest > 0 {
      queue(|pending| {
         pending
            .commands
            .push(statement("DELETE FROM history WHERE at < ?", vec![number(
               oldest,
            )]));
      });
   }
}

fn restore(id: u64, mut row: Entry, options: &Options) -> bool {
   if last_at(&row) < cutoff(options) || row.changes.iter().any(|c| c.at == 0) {
      return false;
   }
   let snapshot = row.message.as_deref().and_then(json::Value::parse);
   row.bot = row
      .bot
      .or_else(|| snapshot.as_ref()?.get("author")?.get("bot")?.boolean());
   row.message = row.message.filter(|_| {
      snapshot.is_some_and(|value| {
         value.get("id").and_then(|id| id.unsigned()) == Some(id)
            && value
               .get("timestamp")
               .and_then(|value| value.text())
               .is_some()
            && value
               .get("author")
               .and_then(|author| author.get("id"))
               .and_then(|id| id.unsigned())
               == row.author
            && row.author.is_some()
      })
   });
   STATE.with_borrow_mut(|state| {
      if state.checked.contains(&id) || excluded_entry(options, &row, state.account) {
         return false;
      }
      let entry = state.slot(id);
      if entry.message.is_some() {
         if entry.changes.is_empty() && entry.content != row.content && row.deleted_at.is_none() {
            row.changes.push(Change {
               text:    std::mem::take(&mut row.content),
               removed: false,
               at:      now(),
            });
            changed(id);
         }
         row.content = std::mem::take(&mut entry.content);
         row.attachments = std::mem::take(&mut entry.attachments);
         row.message = entry.message.take();
      }
      row.changes.append(&mut entry.changes);
      if row.changes.len() > CHANGES_LIMIT {
         row.changes.drain(..row.changes.len() - CHANGES_LIMIT);
      }
      row.deleted_at = entry.deleted_at.or(row.deleted_at);
      row.silent_at = entry.silent_at.or(row.silent_at);
      *entry = row;
      state.checked.insert(id);
      true
   })
}

async fn read(account: u64, sql: String, args: Vec<Value>) -> Result<(), String> {
   let generation = PENDING.with_borrow(|p| p.generation);
   let found = database::query(sql, args).await?;
   if !ENABLED.get()
      || PENDING.with_borrow(|p| p.generation != generation)
      || STATE.with_borrow(|s| s.account != Some(account))
   {
      return Ok(());
   }
   let options = Options::load();
   let mut changed = false;
   for cells in found.rows {
      if let [Value::Text(id), Value::Text(text)] = cells.as_slice()
         && let Ok(id) = id.parse()
         && let Some(row) = Entry::parse(text)
      {
         changed |= restore(id, row, &options);
      }
   }
   if changed {
      redraw(None);
   }
   Ok(())
}

pub(super) async fn load_one(id: u64) {
   if ENABLED.get()
      && let Some(account) = STATE.with_borrow(|s| s.account.filter(|_| !s.checked.contains(&id)))
   {
      let sql = "SELECT id,entry FROM history WHERE account=? AND id=?";
      if let Err(err) = read(account, sql.into(), vec![key(account), key(id)]).await {
         write(Level::Warn, &format!("loading edits: {err}"));
      }
   }
}

pub(super) async fn deleted(channel: u64, low: Option<u64>, high: Option<u64>) {
   if ENABLED.get()
      && let Some(account) = STATE.with_borrow(|s| s.account)
   {
      let sql = "SELECT id,entry FROM history WHERE account=? AND channel=? AND deleted=1
                 AND id>? AND id<? ORDER BY id DESC LIMIT 100";
      if let Err(err) = read(account, sql.into(), vec![
         key(account),
         key(channel),
         key(low.unwrap_or(0)),
         key(high.unwrap_or(u64::MAX)),
      ])
      .await
      {
         write(Level::Warn, &format!("loading deleted messages: {err}"));
      }
   }
}

async fn drain() -> Result<(), String> {
   loop {
      let batch = PENDING.with_borrow_mut(|p| std::mem::take(&mut p.commands));
      if !batch.is_empty() {
         database::transaction(batch).await?;
         continue;
      }
      let Some(account) = STATE.with_borrow(|s| s.account) else {
         break;
      };
      let (generation, ids) = PENDING.with_borrow_mut(|p| {
         let ids = STATE.with_borrow(|s| {
            p.reads.retain(|id| !s.checked.contains(id));
            p.dirty
               .union(&p.reads)
               .filter(|id| !s.checked.contains(id))
               .copied()
               .take(16)
               .collect::<Vec<_>>()
         });
         (p.generation, ids)
      });
      if ids.is_empty() {
         PENDING.with_borrow_mut(collect);
         if PENDING.with_borrow(|p| p.commands.is_empty()) {
            break;
         }
         continue;
      }
      let marks = vec!["?"; ids.len()].join(",");
      let sql = format!("SELECT id,entry FROM history WHERE account=? AND id IN ({marks})");
      let mut args = vec![key(account)];
      args.extend(ids.iter().copied().map(key));
      read(account, sql, args).await?;
      if PENDING.with_borrow(|p| generation == p.generation) {
         STATE.with_borrow_mut(|state| {
            if state.checked.len() >= LIMIT {
               state.checked.retain(|id| state.seen.contains_key(id));
            }
            state.checked.extend(ids);
         });
      }
   }
   Ok(())
}

pub(super) async fn flush() {
   if let Err(err) = drain().await {
      write(Level::Warn, &format!("message history: {err}"));
      toast("Could not update message history");
   }
   PENDING.with_borrow_mut(|p| p.running = false);
}

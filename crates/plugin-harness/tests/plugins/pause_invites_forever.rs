use plugin_harness::scenario;

scenario!(changes_nothing_until_invites_are_paused, |app| {
   assert!(app.requests().is_empty());
});

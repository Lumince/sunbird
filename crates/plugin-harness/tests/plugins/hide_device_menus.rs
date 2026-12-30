use plugin_harness::scenario;

scenario!(hides_both_device_menus, |app| {
   assert_eq!(app.hidden(), ["account.input-menu", "account.output-menu"]);
});

scenario!(shows_a_menu_again_once_switched_off, |app| {
   app.setting("input").switch(false);
   assert_eq!(app.hidden(), ["account.output-menu"]);

   app.setting("input").switch(true);
   assert_eq!(app.hidden(), ["account.output-menu", "account.input-menu"]);
});

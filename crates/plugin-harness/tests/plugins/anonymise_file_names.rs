use plugin_harness::{
   Draft,
   scenario,
};

scenario!(gives_an_upload_ten_random_characters, |app| {
   let names = app.upload(&["holiday-in-rome.png"]);

   let [name] = &names[..] else {
      panic!("one file went up as {names:?}");
   };
   let stem = name.strip_suffix(".png").expect("the extension stays");
   assert_eq!(stem.len(), 10);
   assert!(stem.bytes().all(|byte| byte.is_ascii_alphanumeric()));
});

scenario!(gives_every_upload_the_set_name, |app| {
   app.setting("method").pick("consistent");
   app.setting("prefix").text("up_");

   assert_eq!(app.upload(&["holiday-in-rome.png", "notes.txt"]), [
      "up_image.png",
      "up_image.txt"
   ]);
});

scenario!(keeps_the_random_name_between_1_and_32_long, |app| {
   let length = || app.upload(&["notes"]).concat().len();

   app.setting("randomisedLength").number(4.0);
   assert_eq!(length(), 4);

   app.setting("randomisedLength").number(0.0);
   assert_eq!(length(), 1);

   app.setting("randomisedLength").number(100.0);
   assert_eq!(length(), 32);
});

scenario!(keeps_a_tar_ending_whole, |app| {
   app.setting("method").pick("consistent");

   assert_eq!(app.upload(&["backup.TAR.gz"]), ["image.TAR.gz"]);
});

scenario!(drops_an_ending_that_is_no_file_type, |app| {
   app.setting("method").pick("consistent");

   assert_eq!(
      app.upload(&["README", ".bashrc", "notes.my-ext", "a.abcdefghijklmnopq"]),
      ["image"; 4]
   );
});

scenario!(strips_characters_an_upload_key_cannot_hold, |app| {
   app.setting("method").pick("consistent");
   app.setting("prefix").text("my/pre fix.");
   app.setting("consistent").text("holiday photo!");
   assert_eq!(app.upload(&["a.png"]), ["myprefixholidayphoto.png"]);

   app.setting("prefix").text("");
   app.setting("consistent").text("!!!");
   assert_eq!(app.upload(&["a.png"]), ["image.png"]);
});

scenario!(names_files_by_a_time_that_never_repeats, |app| {
   app.setting("method").pick("timestamp");

   let names = app.upload(&["a.png", "b.png"]);

   let times = names
      .iter()
      .map(|name| {
         name
            .strip_suffix(".png")
            .and_then(|stem| stem.parse::<u64>().ok())
            .unwrap_or_else(|| panic!("{name} is a time and the extension"))
      })
      .collect::<Vec<u64>>();
   assert!(times[0] < times[1], "{names:?}");
});

scenario!(leaves_the_file_types_you_list_alone, |app| {
   app.setting("method").pick("consistent");
   app.setting("keepTypes").text("zip, .APK tar.gz");

   assert_eq!(
      app.upload(&["mods.zip", "app.apk", "backup.tar.gz", "a.png", "unzip", "a.gz"]),
      [
         "mods.zip",
         "app.apk",
         "backup.tar.gz",
         "image.png",
         "image",
         "image.gz"
      ]
   );
});

scenario!(sends_a_kept_name_as_it_was, |app| {
   app.setting("keepTypes").text("zip");

   let posted = app
      .post(
         Draft::new("")
            .uploaded_attachment("my mods.zip", "my_mods.zip")
            .uploaded_attachment("holiday.png", "abc.png"),
      )
      .expect("the message is sent");

   assert_eq!(posted.attachments(), ["my mods.zip", "abc.png"]);
});

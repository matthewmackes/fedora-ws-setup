//! Inline fixtures shaped like the real TVmaze and Wikipedia responses.

pub const TVMAZE_COLUMBO: &str = r#"[
 {"score":1.2,"show":{"id":1234,"name":"Columbo","type":"Scripted","genres":["Drama","Crime","Mystery"],
  "premiered":"1971-09-15","ended":"2003-01-30","rating":{"average":8.6},
  "image":{"medium":"http://static.tvmaze.com/uploads/images/medium_portrait/1/1.jpg","original":"http://static.tvmaze.com/uploads/images/original_untouched/1/1.jpg"},
  "summary":"<p><b>Columbo</b> is a homicide detective &amp; a rumpled genius.</p>"}},
 {"score":0.6,"show":{"id":99,"name":"Columbo Files","type":"Documentary","genres":[],"premiered":"2010-01-01","ended":null,"rating":{"average":null},"image":null,"summary":null}}
]"#;

pub const TVMAZE_SHAMELESS: &str = r#"[
 {"score":1.0,"show":{"id":1,"name":"Shameless","genres":["Drama"],"premiered":"2004-01-13","ended":"2013-05-01","rating":{"average":8.0},"image":{"medium":"http://x/uk.jpg"},"summary":"<p>UK.</p>"}},
 {"score":0.99,"show":{"id":2,"name":"Shameless","genres":["Drama"],"premiered":"2011-01-09","ended":"2021-04-11","rating":{"average":8.1},"image":{"medium":"http://x/us.jpg"},"summary":"<p>US.</p>"}}
]"#;

pub const WIKI_FILM: &str = r#"{"type":"standard","title":"The Shining (film)","description":"1980 film by Stanley Kubrick",
 "extract":"The Shining is a 1980 psychological horror film produced and directed by Stanley Kubrick.",
 "thumbnail":{"source":"https://upload.wikimedia.org/thumb/shining.jpg","width":320,"height":474},
 "originalimage":{"source":"https://upload.wikimedia.org/shining.jpg","width":2000,"height":3000}}"#;

pub const WIKI_DISAMBIG: &str = r#"{"type":"disambiguation","title":"Crash","extract":"Crash may refer to:"}"#;

pub const WIKI_WRONG_THING: &str = r#"{"type":"standard","title":"Heat","description":"Transfer of thermal energy","extract":"In thermodynamics, heat is energy in transfer."}"#;

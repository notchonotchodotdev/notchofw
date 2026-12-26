//! A notice's body as the notification server reads it (T-2206b): escaped only for a server that
//! reads markup.

use notcho_linux::notice_body;

fn capabilities(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

#[test]
fn a_server_without_body_markup_gets_the_text_as_it_is() {
    let plain = capabilities(&["body", "actions", "persistence"]);
    assert_eq!(
        notice_body("can't <b>&</b> \"x\"", &plain),
        "can't <b>&</b> \"x\""
    );
}

#[test]
fn a_server_with_body_markup_gets_every_markup_character_escaped() {
    let markup = capabilities(&["body", "body-markup"]);
    assert_eq!(
        notice_body("can't <b>&</b> \"x\"", &markup),
        "can&apos;t &lt;b&gt;&amp;&lt;/b&gt; &quot;x&quot;"
    );
}

#[test]
fn no_answer_from_the_server_is_plain_text() {
    assert_eq!(notice_body("a & b", &[]), "a & b");
}

#[test]
fn a_capability_only_like_body_markup_is_not_it() {
    let others = capabilities(&["body-markups", "Body-Markup", "body-hyperlinks"]);
    assert_eq!(notice_body("a & b", &others), "a & b");
}

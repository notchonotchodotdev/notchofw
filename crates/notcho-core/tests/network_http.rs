//! The in-memory `HttpClient` fake (spec §3.2): it records what was sent, answers when the test
//! says, at most once, and never after the request was aborted.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use notcho_core::network::{
    HttpClient, HttpError, HttpRequest, HttpResponse, MAX_BODY, MemoryHttpClient,
};
use url::Url;

type Answers = Arc<Mutex<Vec<Result<HttpResponse, HttpError>>>>;

fn request(url: &str) -> HttpRequest {
    HttpRequest {
        method: "GET".into(),
        url: Url::parse(url).unwrap(),
        headers: vec![("accept".into(), "*/*".into())],
        body: Vec::new(),
        timeout: Duration::from_secs(30),
        max_body: MAX_BODY,
    }
}

fn ok(status: u16) -> HttpResponse {
    HttpResponse {
        status,
        headers: Vec::new(),
        body: b"hi".to_vec(),
    }
}

fn send(
    client: &MemoryHttpClient,
    url: &str,
    answers: &Answers,
) -> Box<dyn notcho_core::network::InFlight> {
    let answers = Arc::clone(answers);
    client.send(
        request(url),
        Box::new(move |result| answers.lock().unwrap().push(result)),
    )
}

#[test]
fn it_records_requests_in_order() {
    let client = MemoryHttpClient::default();
    let answers = Answers::default();
    let _a = send(&client, "https://a.example/", &answers);
    let _b = send(&client, "https://b.example/", &answers);
    let sent = client.requests();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], request("https://a.example/"));
    assert_eq!(sent[1].url.as_str(), "https://b.example/");
    assert!(answers.lock().unwrap().is_empty());
}

#[test]
fn it_answers_once_when_told() {
    let client = MemoryHttpClient::default();
    let answers = Answers::default();
    let _a = send(&client, "https://a.example/", &answers);
    assert!(client.respond(0, Ok(ok(200))));
    assert!(!client.respond(0, Ok(ok(500))));
    assert_eq!(*answers.lock().unwrap(), vec![Ok(ok(200))]);
}

#[test]
fn an_aborted_request_is_never_answered() {
    let client = MemoryHttpClient::default();
    let answers = Answers::default();
    let in_flight = send(&client, "https://a.example/", &answers);
    assert!(!client.is_aborted(0));
    in_flight.abort();
    assert!(client.is_aborted(0));
    assert!(!client.respond(0, Err(HttpError::TimedOut)));
    assert!(answers.lock().unwrap().is_empty());
}

#[test]
fn answering_an_unknown_request_does_nothing() {
    let client = MemoryHttpClient::default();
    assert!(!client.respond(3, Ok(ok(200))));
    assert!(!client.is_aborted(3));
}

#[test]
fn http_errors_explain_themselves() {
    let blocked = HttpError::Blocked {
        host: "evil.example".into(),
        address: "10.0.0.7".parse().unwrap(),
    };
    assert_eq!(
        blocked.to_string(),
        "`evil.example` resolves to 10.0.0.7, which plugins may not reach (loopback, private, \
         link-local, CGNAT, multicast or cloud-metadata)"
    );
    assert_eq!(HttpError::TimedOut.to_string(), "the request timed out");
    assert_eq!(
        HttpError::BodyTooLarge.to_string(),
        "the response body is over the request's size limit"
    );
    assert_eq!(
        HttpError::Failed("connection refused".into()).to_string(),
        "connection refused"
    );
}

#[test]
fn bodies_are_capped_at_ten_megabytes() {
    assert_eq!(notcho_core::network::MAX_BODY, 10 * 1024 * 1024);
}

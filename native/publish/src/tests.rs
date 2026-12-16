//! Offline tests. Intercept requests after header/body construction and pass mock
//! replies through the same size, status and JSON checks as production.
use super::*;
use reqwest::blocking::Request;

fn config(job: &str) -> Value {
    json!({
        "job":job, "baseURL":"https://jira.example.test:8443/team/", "project":"demo", "issueType":"작업",
        "n8nURL":"https://automate.example.test/n8n/", "route":format!("dueting-{}", "a".repeat(32)),
        "hookKey":"bc".repeat(32), "token":"jira-only", "apiKey":"management-only",
        "summary":"회의 기록", "description":"h2. 결정\n* 1차 확인\n{{example}}",
        "rows":["do not share"], "key":"never-forward"
    })
}

fn mock(input: &Value, responses: Vec<(u16, Value)>) -> (Result<Value, String>, Vec<Request>) {
    let mut responses = responses.into_iter();
    let mut calls = vec![];
    let result = execute(input, &mut |request, endpoint| {
        calls.push(request);
        let (status, reply) = responses.next().expect("Unexpected request or retry");
        http::decode(endpoint, status, reply.to_string().as_bytes())
    });
    assert!(responses.next().is_none(), "Expected another request");
    (result, calls)
}

fn body(request: &Request) -> Value {
    serde_json::from_slice(request.body().unwrap().as_bytes().unwrap()).unwrap()
}

fn auth(request: &Request, name: &str, expected: &str) {
    let headers = request.headers();
    assert_eq!(headers[name], expected);
    assert!(headers[name].is_sensitive());
    assert_eq!(headers["Accept"], "application/json");
    if request.method() == "POST" {
        assert_eq!(headers["Content-Type"], "application/json; charset=utf-8");
        assert_eq!(headers.len(), 3);
    } else {
        assert_eq!(headers.len(), 2);
    }
}

#[test]
fn jira_create_posts_the_reviewed_fields_once() {
    for (name, expected) in [
        ("작업", json!({"name":"작업"})),
        ("102", json!({"id":"102"})),
    ] {
        let mut input = config("jiraCreate");
        input["issueType"] = json!(name);
        let (result, calls) = mock(
            &input,
            vec![(201, json!({"key":"DEMO-12", "self":"ignore"}))],
        );
        assert_eq!(result.unwrap(), json!({"key":"DEMO-12"}));
        let call = &calls[0];
        auth(call, "Authorization", "Bearer jira-only");
        assert_eq!(call.method(), "POST");
        assert_eq!(
            call.url().as_str(),
            "https://jira.example.test:8443/team/rest/api/2/issue"
        );
        assert_eq!(
            body(call),
            json!({"fields":{
                "project":{"key":"DEMO"}, "issuetype":expected, "summary":input["summary"],
                "description":input["description"]
            }})
        );
    }
}

#[test]
fn checks_do_not_send_meeting_text_and_validate_the_target() {
    for job in ["jiraCheck", "n8nCheck"] {
        let mut input = config(job);
        input["issueType"] = json!("102");
        let reply = json!({"key":"DEMO", "issueTypes":[{"id":102,"name":"작업","subtask":false}]});
        let (result, calls) = mock(&input, vec![(200, reply)]);
        assert_eq!(
            result.unwrap(),
            json!({"project":"DEMO","issueType":"작업"})
        );
        let call = &calls[0];
        if job == "jiraCheck" {
            auth(call, "Authorization", "Bearer jira-only");
            assert_eq!(call.method(), "GET");
            assert_eq!(
                call.url().as_str(),
                "https://jira.example.test:8443/team/rest/api/2/project/DEMO?expand=issueTypes"
            );
            assert!(call.body().is_none());
        } else {
            auth(call, "X-Dueting-Key", text(&input["hookKey"]));
            assert_eq!(body(call), json!({"action":"check"}));
        }
        for bad in [
            json!({"key":"OTHER","issueTypes":[{"id":"102","name":"작업"}]}),
            json!({"key":"DEMO","issueTypes":[{"id":"102","name":"작업","subtask":true}]}),
            json!({"key":"DEMO","issueTypes":[{"id":"102","name":"작업\n설명"}]}),
            json!({"key":"DEMO","issueTypes":[{"id":"103","name":"작업"}]}),
        ] {
            assert!(mock(&input, vec![(200, bad)]).0.is_err());
        }
    }
}

#[test]
fn webhook_receives_only_the_reviewed_text_and_webhook_key() {
    let input = config("n8nCreate");
    let (result, calls) = mock(
        &input,
        vec![(200, json!({"key":"DEMO-3", "extra":"ignored"}))],
    );
    assert_eq!(result.unwrap(), json!({"key":"DEMO-3"}));
    let call = &calls[0];
    auth(call, "X-Dueting-Key", text(&input["hookKey"]));
    assert_eq!(
        call.url().as_str(),
        format!(
            "https://automate.example.test/n8n/webhook/{}",
            text(&input["route"])
        )
    );
    assert_eq!(
        body(call),
        json!({"action":"create", "summary":input["summary"], "description":input["description"]})
    );
}

#[test]
fn provision_credentials_then_publish_the_fixed_revision() {
    let input = config("n8nSetup");
    let (result, calls) = mock(
        &input,
        vec![
            (
                200,
                json!({"id":"hookRef", "name":"untrusted", "data":{"value":"do-not-reflect"}}),
            ),
            (201, json!({"id":"jiraRef"})),
            (200, json!({"id":"flow_1","versionId":"v1"})),
            (200, json!({"id":"flow_1","activeVersionId":"v1"})),
        ],
    );
    assert_eq!(
        result.unwrap(),
        json!({"workflowId":"flow_1", "activated":true})
    );
    let paths = [
        "credentials",
        "credentials",
        "workflows",
        "workflows/flow_1/activate",
    ];
    for (call, path) in calls.iter().zip(paths) {
        auth(call, "X-N8N-API-KEY", "management-only");
        assert_eq!(call.method(), "POST");
        assert_eq!(
            call.url().as_str(),
            format!("https://automate.example.test/n8n/api/v1/{path}")
        );
    }
    assert_eq!(
        body(&calls[0])["data"],
        json!({"name":"X-Dueting-Key", "value":input["hookKey"]})
    );
    assert_eq!(
        body(&calls[1])["data"],
        json!({"name":"Authorization","value":"Bearer jira-only"})
    );
    assert_eq!(body(&calls[3]), json!({"versionId":"v1"}));
    let flow = body(&calls[2]);
    for private in [
        "jira-only",
        "management-only",
        "untrusted",
        "do-not-reflect",
        "회의 기록",
        "1차 확인",
        "do not share",
        "never-forward",
        text(&input["hookKey"]),
    ] {
        assert!(!flow.to_string().contains(private));
    }
    assert_eq!(flow["settings"]["saveExecutionProgress"], false);
    assert_eq!(flow["settings"]["saveDataSuccessExecution"], "none");
    assert_eq!(flow["settings"]["saveDataErrorExecution"], "none");
    let nodes = flow["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 6);
    assert_eq!(nodes[0]["credentials"]["httpHeaderAuth"]["id"], "hookRef");
    assert_eq!(nodes[0]["parameters"]["authentication"], "headerAuth");
    assert_eq!(nodes[0]["parameters"]["path"], input["route"]);
    for node in &nodes[2..4] {
        assert_eq!(node["credentials"]["httpHeaderAuth"]["id"], "jiraRef");
        assert_eq!(node["retryOnFail"], false);
        let options = &node["parameters"]["options"];
        assert_eq!(options["allowUnauthorizedCerts"], false);
        assert_eq!(options["redirect"]["redirect"]["followRedirects"], false);
    }
    assert_eq!(
        nodes[2]["parameters"]["url"],
        "https://jira.example.test:8443/team/rest/api/2/issue"
    );
    assert_eq!(
        nodes[2]["parameters"]["bodyParameters"]["parameters"],
        json!([
            {"name":"fields.project.key","value":"DEMO"},
            {"name":"fields.issuetype.name","value":"작업"},
            {"name":"fields.summary","value":"={{ $json.body.summary }}"},
            {"name":"fields.description","value":"={{ $json.body.description }}"}
        ])
    );
    assert_eq!(nodes[3]["parameters"]["method"], "GET");
    for node in &nodes[4..] {
        assert_eq!(node["parameters"]["includeOtherFields"], false);
    }
}

#[test]
fn existing_credential_and_failed_activation_preserve_workflow_id() {
    let mut input = config("n8nSetup");
    input["token"] = json!("");
    input["jiraCredentialId"] = json!("existing-cred");
    for (status, reply, active) in [
        (200, json!({"id":"42", "active":true}), true),
        (
            200,
            json!({"id":"42", "activeVersionId":null, "active":true}),
            false,
        ),
        (200, json!({"id":"other", "active":true}), false),
        (409, json!({}), false),
    ] {
        let (result, calls) = mock(
            &input,
            vec![
                (200, json!({"id":"hook"})),
                (200, json!({"id":42})),
                (status, reply),
            ],
        );
        assert_eq!(
            result.unwrap(),
            json!({"workflowId":"42","activated":active})
        );
        assert!(body(&calls[1]).to_string().contains("existing-cred"));
        assert_eq!(body(&calls[2]), json!({}));
    }
}

#[test]
fn uncertain_creation_never_retries_or_falls_back_to_another_transport() {
    for (job, success) in [("jiraCreate", 201), ("n8nCreate", 200)] {
        for (status, key) in [
            (success, "OTHER-1"),
            (success, "DEMO-0"),
            (success, "DEMO-1/../"),
            (success, "DEMO-12345678901234567890"),
            (307, "DEMO-1"),
            (504, "DEMO-1"),
            (if success == 201 { 200 } else { 201 }, "DEMO-1"),
        ] {
            let err = mock(
                &config(job),
                vec![(status, json!({"key":key, "detail":"jira-only"}))],
            )
            .0
            .unwrap_err();
            assert!(err.contains("중복"));
            assert!(!err.contains("jira-only"));
        }
    }
    for body in [
        b"[]".to_vec(),
        b"not-json".to_vec(),
        vec![b' '; 2 * 1024 * 1024 + 1],
    ] {
        assert_eq!(
            http::decode(Endpoint::JiraCreate, 201, &body[..]).unwrap_err(),
            CREATE_UNKNOWN
        );
    }
}

#[test]
fn provisioning_stops_immediately_on_failure() {
    for replies in [
        vec![(302, json!({"detail":"private"}))],
        vec![(200, json!({"id":"../../x"}))],
        vec![(200, json!({"id":"jira-only"}))],
        vec![(200, json!({"id":"same"})), (201, json!({"id":"same"}))],
        vec![
            (200, json!({"id":"hook"})),
            (201, json!({"id":"jira"})),
            (503, json!({"detail":"private"})),
        ],
    ] {
        let err = mock(&config("n8nSetup"), replies).0.unwrap_err();
        assert!(err.contains("재시도 전에"));
        assert!(!err.contains("private") && !err.contains("jira-only"));
    }
}

#[test]
fn reject_ambiguous_addresses_before_network() {
    for address in [
        "",
        "http://jira.example.test",
        "https://user@host",
        "https://host:0",
        "https://host:99999",
        "https://host/path?x=y",
        "https://host/#",
        "https://host\n.invalid",
        "https://host\\foo",
        "https://host//jira",
        "https://host/..",
        "https://host/./other",
        "https://host/%2f",
        "https://host/rest/api/2/issue",
        "https://host:",
        "https://127.1",
        "https://[::1]other",
        "https://0177.0.0.1",
        "https://0x7f000001",
    ] {
        let mut input = config("jiraCheck");
        input["baseURL"] = json!(address);
        assert!(mock(&input, vec![]).0.is_err(), "{address}");
    }
}

#[test]
fn malformed_configuration_and_preview_fail_before_any_request() {
    for (field, value) in [
        ("issueType", " =2+2"),
        ("issueType", "jira-only"),
        ("project", "bad/1"),
        ("apiKey", "bad\nheader"),
        ("token", "bad token"),
        ("apiKey", "jira-only"),
        ("n8nURL", "https://host/api/v1/"),
        ("n8nURL", "https://host/n8n/webhook/wrong"),
        ("route", "dueting-abc"),
        ("hookKey", "x"),
        ("token", ""),
        ("jiraCredentialId", "both"),
    ] {
        let mut input = config("n8nSetup");
        input[field] = json!(value);
        assert!(mock(&input, vec![]).0.is_err());
    }
    for job in ["jiraCreate", "n8nCreate"] {
        for (field, value) in [
            ("summary", json!("한\n줄")),
            ("summary", json!("😀".repeat(128))),
            ("description", json!("")),
            ("description", json!("jira-only")),
            ("description", json!("a".repeat(1024 * 1024 + 1))),
        ] {
            let mut input = config(job);
            input[field] = value;
            assert!(mock(&input, vec![]).0.is_err());
        }
    }
    let mut input = config("n8nSetup");
    input["caFile"] = json!("/missing-file/example.pem");
    assert!(http::client(&input).unwrap_err().contains("CA"));
}

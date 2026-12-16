//! Static n8n nodes, provisioned with credential *references* only.
use super::Target;
use serde_json::{json, Value};
use uuid::Uuid;

const CREATE: &str = concat!(
    "={{ !!$json.body && $json.body.action === 'create'",
    " && typeof $json.body.summary === 'string' && $json.body.summary.trim().length > 0",
    r" && $json.body.summary.length <= 255 && !/[\r\n]/.test($json.body.summary)",
    " && typeof $json.body.description === 'string' && $json.body.description.trim().length > 0 }}",
);
const TYPES: &str = concat!(
    "={{ $json.statusCode === 200 && $json.body && Array.isArray($json.body.issueTypes)",
    " ? $json.body.issueTypes.filter(t => t && typeof t.name === 'string'",
    " && (typeof t.id === 'string' || typeof t.id === 'number'))",
    " .map(t => ({ id: String(t.id), name: t.name, subtask: !!t.subtask })) : [] }}",
);

fn request(method: &str, url: &str) -> Value {
    json!({
        "method":method, "url":url,
        "authentication":"genericCredentialType", "genericAuthType":"httpHeaderAuth",
        "options":{
            "timeout":20000, "allowUnauthorizedCerts":false,
            "redirect":{"redirect":{"followRedirects":false}},
            "response":{"response":{"fullResponse":true,"responseFormat":"json"}}
        }
    })
}

fn output(key: String, types: bool) -> Value {
    let mut assignments = vec![json!({"name":"key", "type":"string", "value":key})];
    if types {
        assignments.push(json!({"name":"issueTypes", "type":"array", "value":TYPES}));
    }
    json!({"mode":"manual", "includeOtherFields":false, "assignments":{"assignments":assignments}, "options":{}})
}

fn to(names: &[&str]) -> Value {
    let ports: Vec<_> = names
        .iter()
        .map(|name| json!([{"node":name, "type":"main", "index":0}]))
        .collect();
    json!({"main":ports})
}

pub(super) fn build(
    route: &str,
    target: &Target<'_>,
    hook: (&str, &str),
    jira: (&str, &str),
) -> Value {
    let project = &target.project;
    let uid = |name: &str| {
        Uuid::new_v5(&Uuid::NAMESPACE_URL, format!("{route}/{name}").as_bytes()).to_string()
    };
    let node = |name: &str, kind: &str, version: Value, position: [i32; 2], parameters: Value| {
        json!({"id":uid(name), "name":name, "type":format!("n8n-nodes-base.{kind}"),
               "typeVersion":version, "position":position, "parameters":parameters})
    };
    let credential = |(id, name): (&str, &str)| json!({"httpHeaderAuth":{"id":id, "name":name}});

    let mut webhook = node(
        "Dueting",
        "webhook",
        json!(2),
        [0, 0],
        json!({
            "httpMethod":"POST", "path":route, "authentication":"headerAuth",
            "responseMode":"lastNode", "responseData":"firstEntryJson", "options":{}
        }),
    );
    webhook["webhookId"] = Value::String(uid("webhook"));
    webhook["credentials"] = credential(hook);
    let branch = node(
        "Create requested",
        "if",
        json!(2),
        [240, 0],
        json!({
            "conditions":{
                "options":{"caseSensitive":true, "typeValidation":"strict", "version":1},
                "conditions":[{
                    "id":uid("condition"), "leftValue":CREATE, "rightValue":"",
                    "operator":{"type":"boolean", "operation":"true", "singleValue":true}
                }],
                "combinator":"and"
            }, "options":{}
        }),
    );

    // The HTTP Request node expands dotted fields. Wiki text stays in separate data values.
    let mut create = request("POST", &target.create_url());
    create["sendBody"] = json!(true);
    create["contentType"] = json!("json");
    create["specifyBody"] = json!("keypair");
    create["bodyParameters"] = json!({"parameters":[
        {"name":"fields.project.key", "value":project},
        {"name":format!("fields.issuetype.{}",target.by), "value":target.issue_type},
        {"name":"fields.summary", "value":"={{ $json.body.summary }}"},
        {"name":"fields.description", "value":"={{ $json.body.description }}"}
    ]});
    let mut post = node(
        "Create issue",
        "httpRequest",
        json!(4.2),
        [480, -140],
        create,
    );
    let mut get = node(
        "Check project",
        "httpRequest",
        json!(4.2),
        [480, 140],
        request("GET", &target.check_url()),
    );
    for req in [&mut post, &mut get] {
        req["credentials"] = credential(jira);
        req["retryOnFail"] = json!(false);
    }
    // Only an already validated ASCII project key is interpolated into expressions.
    let issue_key = concat!(
        "={{ $json.statusCode === 201 && $json.body && typeof $json.body.key === 'string'",
        " && /^PROJECT-[1-9][0-9]{0,18}$/.test($json.body.key) ? $json.body.key : '' }}"
    )
    .replace("PROJECT", project);
    let project_key = "={{ $json.statusCode === 200 && $json.body && $json.body.key === 'PROJECT' ? $json.body.key : '' }}".replace("PROJECT",project);

    json!({
        "name":format!("Dueting · Jira · {project} · {}", &route[route.len()-8..]),
        "nodes":[webhook, branch, post, get,
            node("Issue key", "set", json!(3.4), [720,-140], output(issue_key, false)),
            node("Project types", "set", json!(3.4), [720,140], output(project_key, true))
        ],
        "connections":{
            "Dueting":to(&["Create requested"]),
            "Create requested":to(&["Create issue","Check project"]),
            "Create issue":to(&["Issue key"]),
            "Check project":to(&["Project types"])
        },
        "settings":{
            "executionOrder":"v1", "saveExecutionProgress":false, "saveManualExecutions":false,
            "saveDataErrorExecution":"none", "saveDataSuccessExecution":"none"
        }
    })
}

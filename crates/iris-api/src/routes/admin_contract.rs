//! Wire schemas for the admin endpoints that build JSON rows dynamically.
//! Keep required-but-nullable fields distinct from omitted request properties.
use utoipa::openapi::{
    path::{OperationBuilder, ParameterBuilder, ParameterIn},
    request_body::RequestBodyBuilder,
    schema::SchemaType,
    security::{Http, HttpAuthScheme, SecurityScheme},
    Array, Content,
    HttpMethod::{self, Delete, Get, Patch, Post, Put},
    Object, ObjectBuilder, OpenApi, Required, ResponseBuilder, Schema, SecurityRequirement, Type,
};

mod reports;

pub(super) struct AdminContract;

impl utoipa::Modify for AdminContract {
    fn modify(&self, doc: &mut OpenApi) {
        doc.components.get_or_insert_default().add_security_scheme(
            "session",
            SecurityScheme::Http(Http::new(HttpAuthScheme::Bearer)),
        );
        access(doc);
        users(doc);
        credentials(doc);
        reports::document(doc);
        actions(doc);
        stream(doc);
    }
}

fn string() -> Schema {
    Object::with_type(Type::String).into()
}
fn nullable() -> Schema {
    Object::with_type(SchemaType::Array(vec![Type::String, Type::Null])).into()
}
fn integer() -> Schema {
    Object::with_type(Type::Integer).into()
}
fn boolean() -> Schema {
    Object::with_type(Type::Boolean).into()
}
fn json_value() -> Schema {
    Object::with_type(SchemaType::AnyValue).into()
}
fn secret(min: usize) -> Schema {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .write_only(Some(true))
        .min_length(Some(min))
        .into()
}

fn object<const N: usize>(fields: [(&str, Schema); N]) -> ObjectBuilder {
    fields
        .into_iter()
        .fold(ObjectBuilder::new(), |schema, (field, kind)| {
            schema.property(field, kind).required(field)
        })
}

fn json(description: &str, body: impl Into<Schema>) -> ResponseBuilder {
    ResponseBuilder::new()
        .description(description)
        .content("application/json", Content::new(Some(body.into())))
}

fn error(description: &str) -> ResponseBuilder {
    let details =
        object([("code", string()), ("message", string())]).property("details", json_value());
    json(description, object([("error", details.into())]))
}

fn operation(permission: &str) -> OperationBuilder {
    let op = OperationBuilder::new()
        .security(SecurityRequirement::new("session", Vec::<String>::new()))
        .extensions(Some([("x-permission", permission)].into_iter().collect()))
        .response("401", error("Invalid credentials or session"));
    if permission == "session" {
        op
    } else {
        op.response("403", error("Permission denied"))
    }
}

fn input(body: ObjectBuilder) -> Option<utoipa::openapi::request_body::RequestBody> {
    Some(
        RequestBodyBuilder::new()
            .required(Some(Required::True))
            .content("application/json", Content::new(Some(body)))
            .build(),
    )
}

fn data(schema: impl Into<Schema>) -> ResponseBuilder {
    json("Public result", object([("data", schema.into())]))
}

fn add(doc: &mut OpenApi, verb: HttpMethod, path: &str, mut op: OperationBuilder) {
    if path.contains("{id}") {
        op = op
            .parameter(
                ParameterBuilder::new()
                    .name("id")
                    .parameter_in(ParameterIn::Path)
                    .required(Required::True)
                    .schema(Some(string())),
            )
            .response("404", error("Resource unavailable"));
    }
    doc.paths
        .add_path_operation(format!("/api/v1{path}"), vec![verb], op);
}

fn query(name: &str, kind: Schema) -> ParameterBuilder {
    ParameterBuilder::new()
        .name(name)
        .parameter_in(ParameterIn::Query)
        .required(Required::False)
        .schema(Some(kind))
}

fn page(doc: &mut OpenApi, path: &str, permission: &str, row: ObjectBuilder) {
    let meta = object([
        ("total", integer()),
        ("page", integer()),
        ("page_size", integer()),
    ]);
    let reply = object([("data", Array::new(row).into()), ("meta", meta.into())]);
    let mut op = operation(permission)
        .parameter(query("page", integer()).description(Some("One-based, defaults to 1")))
        .parameter(query("page_size", integer()).description(Some("Defaults to 50, maximum 200")))
        .parameter(
            query("q", string())
                .description(Some("Literal case-insensitive search before pagination")),
        )
        .response("200", json("Matching rows and filtered total", reply));
    if path == "/monitoring/probes" {
        op = op.parameter(query("account_id", string()));
    }
    if path == "/dmarc/reports" {
        op = op.parameter(
            query("domain", string()).description(Some("Exact sending domain before pagination")),
        );
    }
    add(doc, Get, path, op);
}

fn access(doc: &mut OpenApi) {
    let ok = || data(object([("ok", boolean())]));
    let roles = object([
        ("id", string()),
        ("name", string()),
        ("description", nullable()),
        ("builtin", boolean()),
        ("permissions", Array::new(string()).into()),
    ]);
    let password = || object([("new_password", secret(12))]);
    add(
        doc,
        Post,
        "/auth/password",
        operation("session")
            .request_body(input(
                password()
                    .property("current_password", secret(1))
                    .required("current_password"),
            ))
            .response("200", ok())
            .response("400", error("Invalid new password")),
    );
    add(
        doc,
        Get,
        "/roles",
        operation("user:read").response("200", data(Array::new(roles))),
    );
    add(
        doc,
        Post,
        "/users/{id}/password",
        operation("user:write")
            .request_body(input(password()))
            .response("200", ok())
            .response("400", error("Invalid new password")),
    );
}

fn users(doc: &mut OpenApi) {
    let user = || {
        object([
            ("id", string()),
            ("email", string()),
            ("enabled", boolean()),
            ("roles", Array::new(string()).into()),
            ("mfa_enrolled", boolean()),
            ("mfa_confirmed", boolean()),
        ])
    };
    page(doc, "/users", "user:read", user());
    let changes = || {
        ObjectBuilder::new()
            .property("enabled", boolean())
            .property("roles", Array::new(string()))
    };
    add(
        doc,
        Post,
        "/users",
        operation("user:write")
            .request_body(input(
                changes()
                    .property("email", string())
                    .required("email")
                    .property("password", secret(12))
                    .required("password"),
            ))
            .response("201", data(user()))
            .response("400", error("Invalid user")),
    );
    add(
        doc,
        Patch,
        "/users/{id}",
        operation("user:write")
            .request_body(input(changes()))
            .response("200", data(user()))
            .response("400", error("Invalid roles"))
            .response("409", error("Last enabled owner")),
    );
}

fn credentials(doc: &mut OpenApi) {
    let mailbox = object([
        ("provider", string()),
        ("host", string()),
        ("username", string()),
    ])
    .property("port", integer())
    .property("protocol", string())
    .property("enabled", boolean());
    let credential =
        object([("name", string()), ("username", string())]).property("max_recipients", integer());
    let public = || {
        object([
            ("id", string()),
            ("enabled", boolean()),
            ("username", string()),
        ])
    };
    let account = public()
        .property("provider", string())
        .required("provider")
        .property("host", string())
        .required("host")
        .property("protocol", string())
        .required("protocol")
        .property("port", integer())
        .required("port");
    let injector = public()
        .property("name", string())
        .required("name")
        .property("max_recipients", integer())
        .required("max_recipients")
        .build();
    credential_routes(
        doc,
        "/monitoring/accounts",
        "monitoring:write",
        mailbox,
        account.build(),
    );
    credential_routes(
        doc,
        "/injection-credentials",
        "injection:write",
        credential,
        injector.clone(),
    );
    add(
        doc,
        Put,
        "/injection-credentials/{id}/enabled",
        operation("injection:write")
            .request_body(input(object([("enabled", boolean())])))
            .response("200", data(injector)),
    );
}

fn credential_routes(
    doc: &mut OpenApi,
    path: &str,
    permission: &str,
    body: ObjectBuilder,
    row: Object,
) {
    add(
        doc,
        Post,
        path,
        operation(permission)
            .request_body(input(
                body.property("password", secret(1)).required("password"),
            ))
            .response("201", data(row))
            .response("400", error("Invalid credentials")),
    );
    add(
        doc,
        Put,
        &format!("{path}/{{id}}/password"),
        operation(permission)
            .request_body(input(object([("password", secret(1))])))
            .response(
                "204",
                ResponseBuilder::new().description("Password updated"),
            )
            .response("400", error("Invalid password")),
    );
}

fn actions(doc: &mut OpenApi) {
    for (path, permission) in [
        ("/injection-credentials/{id}", "injection:write"),
        ("/inbound-routes/{id}", "webhook:write"),
        ("/subject-classifications/{id}", "settings:write"),
        ("/event-processors/{id}", "settings:write"),
    ] {
        add(
            doc,
            Delete,
            path,
            operation(permission).response("204", ResponseBuilder::new().description("Deleted")),
        );
    }
    add(
        doc,
        Patch,
        "/dkim-domains/{id}/enabled",
        operation("dkim:write")
            .request_body(input(object([("enabled", boolean())])))
            .response(
                "200",
                data(object([("id", string()), ("enabled", boolean())])),
            ),
    );
    add(
        doc,
        Post,
        "/blueprints/seed",
        operation("vmta:write").response("200", data(object([("created", integer())]))),
    );
    add(
        doc,
        Post,
        "/event-processors/{id}/test",
        operation("settings:write").response("409", error("Event processors unavailable")),
    );
}

fn stream(doc: &mut OpenApi) {
    let event = object([
        ("topic", string()),
        ("kumo_id", string()),
        ("type", string()),
        ("recipient", nullable()),
        ("domain", nullable()),
    ]);
    add(
        doc,
        Get,
        "/events/stream",
        operation("mail:read").response(
            "200",
            ResponseBuilder::new()
                .description("SSE frames carrying JSON mail updates")
                .content("text/event-stream", Content::new(Some(event))),
        ),
    );
}

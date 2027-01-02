#[cfg(test)]
mod tests;

use tog_tool::ToolsetDefinition;

pub fn render_tools_page(toolset: &ToolsetDefinition) -> String {
    let mut page = String::from(
        "<!doctype html>\n\
         <html lang=\"en\">\n\
         <head>\n\
         <meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <title>tog-remote tools</title>\n\
         </head>\n\
         <body>\n\
         <h1>tog-remote tools</h1>\n\
         <p>You are connected to an experimental tog-remote instance.</p>\n\
         <p>POST a JSON tool invocation to the relative endpoint <code>./tools</code> with\n\
         <code>{\"name\": \"tool_name\", \"arguments\": {...}}</code>. Each response is JSON:\n\
         <code>{\"result\": ...}</code> on success, or\n\
         <code>{\"error\": {\"kind\": ..., \"message\": ...}}</code> on failure.</p>\n\
         <h2>Available tools</h2>\n\
         <ul>\n",
    );
    for tool in toolset.tools() {
        page.push_str("<li><strong><code>");
        page.push_str(&escape_html(tool.name().as_str()));
        page.push_str("</code></strong> &mdash; ");
        page.push_str(&escape_html(tool.description().unwrap_or_default()));
        page.push_str("\n<pre><code>");
        page.push_str(&escape_html(&schema_json(tool.input_schema())));
        page.push_str("</code></pre></li>\n");
    }
    page.push_str(
        "</ul>\n\
         <h2>Try it</h2>\n\
         <label for=\"request\">Request (JSON)</label>\n\
         <textarea id=\"request\" rows=\"8\" cols=\"70\">{\"name\": \"tog_echo\", \"arguments\": {\"message\": \"Hello from ChatGPT\"}}</textarea>\n\
         <button id=\"execute\" type=\"button\">Execute</button>\n\
         <p>Status: <span id=\"status\">idle</span></p>\n\
         <pre id=\"response\"></pre>\n\
         <script>\n\
         'use strict';\n\
         const textarea = document.getElementById(\"request\");\n\
         const button = document.getElementById(\"execute\");\n\
         const response = document.getElementById(\"response\");\n\
         const status = document.getElementById(\"status\");\n\
         let invocation = 0;\n\
         button.addEventListener(\"click\", async () => {\n\
           button.disabled = true;\n\
           response.textContent = \"\";\n\
           status.textContent = \"running\";\n\
           invocation += 1;\n\
           const current = invocation;\n\
           const started = performance.now();\n\
           try {\n\
             const payload = JSON.parse(textarea.value);\n\
             const fetched = await fetch(\"./tools\", {\n\
               method: \"POST\",\n\
               headers: { \"Content-Type\": \"application/json\" },\n\
               body: JSON.stringify({ name: payload.name, arguments: payload.arguments })\n\
             });\n\
             const data = await fetched.json();\n\
             const durationMs = Math.round((performance.now() - started) * 100) / 100;\n\
             response.textContent = JSON.stringify({ invocation: current, duration_ms: durationMs, response: data }, null, 2);\n\
             status.textContent = \"completed\";\n\
           } catch (error) {\n\
             const durationMs = Math.round((performance.now() - started) * 100) / 100;\n\
             response.textContent = JSON.stringify({ invocation: current, duration_ms: durationMs, error: String(error) }, null, 2);\n\
             status.textContent = \"failed\";\n\
           } finally {\n\
             button.disabled = false;\n\
           }\n\
         });\n\
         </script>\n\
         </body>\n\
         </html>\n",
    );
    page
}

fn schema_json(schema: &schemars::Schema) -> String {
    serde_json::to_string_pretty(schema).expect("the tool schema should serialize")
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

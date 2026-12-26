use serde_json::{Value, json};

pub fn tools() -> Value {
    let descriptors = [
        (
            "unslop_rewrite",
            "text の原文を自然な日本語に書き直します。回答の範囲を見直す場合は question に相手の質問や依頼を指定してください。Codex CLI が ChatGPT サブスクのログインで原文と指定された補助情報を送ります。",
            json!({"text":{"type":"string"},"question":{"type":"string","minLength":1,"maxLength":crate::rewrite::MAX_QUESTION_CHARS},"profile":{"type":"object"},"preserve":{"type":"array","items":{"type":"string"}},"context":crate::rewrite::context_schema()}),
            vec!["text"],
        ),
        (
            "unslop_analyze",
            "text に原稿を指定すると、読み手が迷いそうな表現と、その位置を返します。",
            json!({"text":{"type":"string"}}),
            vec!["text"],
        ),
        (
            "unslop_compare",
            "original に原文、rewrite に改稿を指定してください。変更箇所を含む範囲と、数量表現などを照合した結果を返します。",
            json!({"original":{"type":"string"},"rewrite":{"type":"string"}}),
            vec!["original", "rewrite"],
        ),
        (
            "unslop_plan",
            "text に原稿を指定すると、分析結果と推敲の手順を返します。参考情報を結果に添えるには、context に文字列を指定してください。",
            json!({"text":{"type":"string"},"context":{"type":"string"}}),
            vec!["text"],
        ),
        (
            "unslop_features",
            "text を省略すると、対応するルールや集計項目を返します。text を指定すると、本文を集計した結果も返します。",
            json!({"text":{"type":"string"}}),
            vec![],
        ),
        (
            "unslop_style_learn",
            "examples の before と after に修正前後の文章を指定してください。改行や空行、句読点の修正を文体設定 profile にまとめて返します。",
            json!({"examples":{"type":"array","items":{"type":"object","properties":{"before":{"type":"string"},"after":{"type":"string"}},"required":["before","after"],"additionalProperties":false}},"profile":{"type":"object"}}),
            vec!["examples"],
        ),
        (
            "unslop_style_review",
            "text に見直す原稿、profile に保存した文体設定を指定してください。改行や空行、句読点を見直す候補を返します。",
            json!({"text":{"type":"string"},"profile":{"type":"object"}}),
            vec!["text", "profile"],
        ),
    ];
    json!({"tools":descriptors.into_iter().map(|(name,description,properties,required)|json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},"annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":name == "unslop_rewrite"}})).collect::<Vec<_>>()})
}

#[cfg(feature = "mcp")]
mod transport {
    use super::*;
    use rmcp::{
        ErrorData, RoleServer, ServerHandler, ServiceExt, model::*, service::RequestContext,
    };

    #[derive(Clone)]
    struct WritingServer;
    impl ServerHandler for WritingServer {
        fn get_info(&self) -> ServerConfig {
            let identity = Implementation::new(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
            ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
                .with_server_info(identity)
                .with_instructions(
                    "原稿を点検するには unslop_analyze、見直す手順を知るには unslop_plan を使ってください。点検結果は文章を見直すための候補です。作者の判定には使えません。\n改稿を頼まれたときは、送ってよい原稿を unslop_rewrite に渡してください。Codex CLI が原稿と指定された補助設定を ChatGPT に送ります。意味が保たれたかは、原文と改稿を読み比べてください。",
                )
        }
        async fn list_tools(
            &self,
            _request: Option<PaginatedRequestParams>,
            context: RequestContext<RoleServer>,
        ) -> Result<ListToolsResult, ErrorData> {
            let _ = context;
            let items: Vec<Tool> = serde_json::from_value(tools()["tools"].clone())
                .map_err(|_| ErrorData::internal_error("tool schema", None))?;
            Ok(ListToolsResult::with_all_items(items))
        }
        async fn call_tool(
            &self,
            request: CallToolRequestParams,
            context: RequestContext<RoleServer>,
        ) -> Result<CallToolResponse, ErrorData> {
            let action = match request.name.as_ref() {
                "unslop_rewrite" => "rewrite",
                "unslop_analyze" => "analyze",
                "unslop_compare" => "compare",
                "unslop_plan" => "plan",
                "unslop_features" => "features",
                "unslop_style_learn" => "style_learn",
                "unslop_style_review" => "style_review",
                _ => return Err(ErrorData::invalid_params("Unknown tool", None)),
            };
            let mut arguments = request.arguments.unwrap_or_default();
            if arguments.contains_key("action") {
                return Err(ErrorData::invalid_params("Unexpected action", None));
            }
            arguments.insert("action".into(), json!(action));
            let input = Value::Object(arguments);
            let result = if action == "rewrite" {
                let cancel = crate::rewrite::Cancellation::default();
                struct CancelOnDrop(crate::rewrite::Cancellation);
                impl Drop for CancelOnDrop {
                    fn drop(&mut self) {
                        self.0.cancel();
                    }
                }
                let guard = CancelOnDrop(cancel.clone());
                let mut task = tokio::task::spawn_blocking(move || {
                    crate::rewrite::run_cancelled(&input, cancel)
                });
                let result = tokio::select! {
                    result = &mut task => result,
                    _ = context.ct.cancelled() => {
                        guard.0.cancel();
                        task.await
                    }
                };
                drop(guard);
                result
                    .map_err(|_| ErrorData::internal_error("AI処理の実行に失敗しました。", None))?
            } else {
                crate::dispatch(&input)
            };
            Ok(match result {
                Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
                Err(error) => CallToolResult::error(vec![ContentBlock::text(error.to_string())]),
            }
            .into())
        }
    }
    pub async fn serve() -> Result<(), Box<dyn std::error::Error>> {
        let running = WritingServer.serve(rmcp::transport::stdio()).await?;
        running.waiting().await?;
        Ok(())
    }
}
#[cfg(feature = "mcp")]
pub use transport::serve;

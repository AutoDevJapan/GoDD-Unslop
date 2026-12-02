use serde_json::{Value, json};
use std::{
    ffi::OsStr,
    io::{self, Read, Write},
    path::Path,
    process::ExitCode,
};

mod claude_display;

fn read(path: Option<&str>, limit: usize) -> Result<String, String> {
    let mut input: Box<dyn Read> = match path {
        None | Some("-") => Box::new(io::stdin()),
        Some(name) => Box::new(std::fs::File::open(name).map_err(|e| e.to_string())?),
    };
    let mut bytes = Vec::new();
    input
        .by_ref()
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("入力がサイズの上限を超えています。".into());
    }
    String::from_utf8(bytes).map_err(|_| "UTF-8の文章を指定してください。".into())
}
fn run(args: Vec<String>) -> Result<u8, String> {
    let command = args.first().map(String::as_str).unwrap_or("help");
    if matches!(command, "help" | "--help" | "-h") {
        println!(
            "godd-unslop --version
godd-unslop format [FILE|-]
godd-unslop analyze|plan|features [FILE|-] [--json] [--strict]
godd-unslop compare ORIGINAL REWRITE [--json] [--strict]
godd-unslop style-learn|style-review [JSON_FILE|-]
godd-unslop dispatch [JSON_FILE|-]
godd-unslop rewrite [JSON_FILE|-]
godd-unslop install-skill SKILLS_ROOT
godd-unslop install-repo [--check] [REPOSITORY]
godd-unslop uninstall-repo [REPOSITORY]
godd-unslop relationship-put [JSON_FILE|-]
godd-unslop relationship-get|relationship-delete ID
godd-unslop relationship-list
godd-unslop rewrite-for|context-for ID [JSON_FILE|-]
godd-unslop serve

標準入力から読むには、[FILE|-] や [JSON_FILE|-] の位置に - を指定するか、ファイル名を省略してください。
compare で標準入力を使う場合は、原文か改稿のどちらか一方に - を指定してください。
install-repo と uninstall-repo は、リポジトリのパスを省略すると現在のフォルダーを使います。
install-repo --check は、ファイルに書き込まず、変更が必要なファイルの一覧を表示します。
ルールや集計項目の一覧だけを表示するには、godd-unslop features --catalog を実行してください。

終了コード
  0  正常に終了しました。
  1  --strict を付けたときに、指摘があるか原文と改稿に差があります。
     install-repo --check では、導入や更新が必要です。
  2  入力に誤りがあるか、実行に失敗しました。"
        );
        return Ok(0);
    }
    if command == "format" {
        if args.len() > 2
            || args
                .get(1)
                .is_some_and(|path| path.starts_with('-') && path != "-")
        {
            return Err("format には文章のファイルを1つ指定してください。標準入力を使う場合はファイル名を省略するか - を指定してください。".into());
        }
        let original = read(
            args.get(1).map(String::as_str),
            godd_unslop::MAX_FORMAT_BYTES,
        )?;
        let formatted = godd_unslop::format_prose(&original).map_err(|e| e.to_string())?;
        let mut output = io::stdout().lock();
        output
            .write_all(formatted.as_bytes())
            .and_then(|()| output.flush())
            .map_err(|_| "補正した文章を書き出せません。".to_string())?;
        return Ok(0);
    }
    if command == "claude-display" {
        if args.len() != 1 {
            return Err("claude-displayの入力は標準入力で受け取ります。".into());
        }
        println!("{}", claude_display::run());
        return Ok(0);
    }
    if command == "install-skill" {
        if args.len() != 2 {
            return Err("install-skill には、アプリが Skill を探すフォルダーを1つ指定してください。その下に godd-unslop/SKILL.md を保存します。".into());
        }
        let path = godd_unslop::skill::install(std::path::Path::new(&args[1]))
            .map_err(|e| e.to_string())?;
        println!("{}", json!({"installed":path}));
        return Ok(0);
    }
    if matches!(
        command,
        "relationship-put"
            | "relationship-get"
            | "relationship-list"
            | "relationship-delete"
            | "rewrite-for"
            | "context-for"
    ) {
        use godd_unslop::relationships::{Relationship, Store, apply_recipient, default_path};
        let path = default_path().map_err(|e| e.to_string())?;
        let result = match command {
            "relationship-put" if args.len() <= 2 => {
                let record: Relationship =
                    serde_json::from_str(&read(args.get(1).map(String::as_str), 32 * 1024)?)
                        .map_err(|_| "相手の設定をJSONで指定してください。".to_string())?;
                let store = Store::open(&path, true).map_err(|e| e.to_string())?;
                store.put(&record).map_err(|e| e.to_string())?;
                json!({"saved":true,"id":record.id})
            }
            "relationship-get" if args.len() == 2 => {
                let store = Store::open(&path, false).map_err(|e| e.to_string())?;
                json!({"relationship":store.get(&args[1]).map_err(|e|e.to_string())?})
            }
            "relationship-list" if args.len() == 1 => {
                let store = Store::open(&path, false).map_err(|e| e.to_string())?;
                json!({"relationships":store.list().map_err(|e|e.to_string())?})
            }
            "relationship-delete" if args.len() == 2 => {
                let store = Store::open(&path, false).map_err(|e| e.to_string())?;
                json!({"deleted":store.delete(&args[1]).map_err(|e|e.to_string())?})
            }
            "rewrite-for" | "context-for" if args.len() == 2 || args.len() == 3 => {
                let request: Value =
                    serde_json::from_str(&read(args.get(2).map(String::as_str), 2 * 1024 * 1024)?)
                        .map_err(|_| "書き換える文章をJSONで指定してください。".to_string())?;
                let store = Store::open(&path, false).map_err(|e| e.to_string())?;
                let request =
                    apply_recipient(&store, &args[1], &request).map_err(|e| e.to_string())?;
                if command == "context-for" {
                    json!({"recipient_id":args[1],"context":request["context"],"sends_to_ai":false})
                } else {
                    godd_unslop::dispatch(&request).map_err(|e| e.to_string())?
                }
            }
            _ => {
                return Err(
                    "相手の設定を登録するには JSON を、取得または削除するには相手の ID を指定してください。コマンドごとの引数は godd-unslop --help で確認できます。".into(),
                );
            }
        };
        println!(
            "{}",
            serde_json::to_string_pretty(&result).map_err(|_| "結果を出力できません。")?
        );
        return Ok(0);
    }
    let mut strict = false;
    let mut catalog = false;
    let mut paths = Vec::new();
    for arg in &args[1..] {
        match arg.as_str() {
            "--json" => {}
            "--strict" => strict = true,
            "--catalog" => catalog = true,
            s if s.starts_with('-') && s != "-" => return Err("未対応のオプションです。".into()),
            _ => paths.push(arg.as_str()),
        }
    }
    if paths.len() > if command == "compare" { 2 } else { 1 } {
        return Err("入力ファイルが多すぎます。".into());
    }
    if catalog && (command != "features" || !paths.is_empty()) {
        return Err("--catalog を使うには、入力ファイルを指定せず godd-unslop features --catalog を実行してください。".into());
    }
    let json_limit = 2 * 1024 * 1024;
    let action = match command {
        "analyze" | "plan" => {
            json!({"action":command,"text":read(paths.first().copied(), godd_unslop::MAX_TEXT_BYTES)?})
        }
        "features" if catalog => json!({"action":"features"}),
        "features" => {
            json!({"action":"features","text":read(paths.first().copied(), godd_unslop::MAX_TEXT_BYTES)?})
        }
        "compare" => {
            if paths.len() != 2 || paths.iter().filter(|p| **p == "-").count() > 1 {
                return Err("原文と改稿を1つずつ指定してください。標準入力を使う場合は、どちらか一方だけを - にしてください。".into());
            }
            json!({"action":"compare","original":read(Some(paths[0]), godd_unslop::MAX_TEXT_BYTES)?,"rewrite":read(Some(paths[1]), godd_unslop::MAX_TEXT_BYTES)?})
        }
        "rewrite" | "style-learn" | "style-review" => {
            let mut value: Value = serde_json::from_str(&read(paths.first().copied(), json_limit)?)
                .map_err(|_| "JSON入力を確認してください。".to_string())?;
            value
                .as_object_mut()
                .ok_or("入力にはJSONオブジェクトを指定してください。")?
                .insert("action".into(), json!(command.replace('-', "_")));
            value
        }
        "dispatch" => serde_json::from_str::<Value>(&read(paths.first().copied(), json_limit)?)
            .map_err(|_| "JSON入力を確認してください。".to_string())?,
        _ => return Err("未対応のコマンドです。".into()),
    };
    let result = godd_unslop::dispatch(&action).map_err(|e| e.to_string())?;
    let flagged = result
        .get("findings")
        .and_then(Value::as_array)
        .is_some_and(|v| !v.is_empty())
        || result
            .pointer("/analysis/findings")
            .and_then(Value::as_array)
            .is_some_and(|v| !v.is_empty())
        || result.get("changed").and_then(Value::as_bool) == Some(true);
    println!(
        "{}",
        serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
    );
    Ok(u8::from(strict && flagged))
}
fn main() -> ExitCode {
    let mut raw_args = std::env::args_os().skip(1);
    let first = raw_args.next();
    if first
        .as_ref()
        .is_some_and(|arg| arg == "--version" || arg == "-V")
    {
        if raw_args.next().is_some() {
            eprintln!("バージョンを表示するには、--version または -V を単独で指定してください。");
            return ExitCode::from(2);
        }
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if let Some(command @ ("install-repo" | "uninstall-repo")) =
        first.as_deref().and_then(OsStr::to_str)
    {
        let first_arg = raw_args.next();
        let check =
            command == "install-repo" && first_arg.as_deref() == Some(OsStr::new("--check"));
        let root = if check { raw_args.next() } else { first_arg };
        if raw_args.next().is_some() {
            eprintln!("godd-unslop --help で使い方を確認してください。");
            return ExitCode::from(2);
        }
        let root = root.as_deref().map_or(Path::new("."), Path::new);
        let result = if check {
            godd_unslop::repository_skill::check(root)
        } else if command == "install-repo" {
            godd_unslop::repository_skill::install(root)
        } else {
            godd_unslop::repository_skill::uninstall(root)
        };
        return match result {
            Ok(paths) => {
                let needs_changes = !paths.is_empty();
                let paths: Vec<_> = paths
                    .iter()
                    .map(|path| {
                        let text = path.to_string_lossy();
                        if cfg!(windows) {
                            text.replace('/', r"\")
                        } else {
                            text.into_owned()
                        }
                    })
                    .collect();
                if check {
                    println!("{}", json!({"needs_changes": paths}));
                    return ExitCode::from(u8::from(needs_changes));
                }
                println!("{}", json!({"changed": paths}));
                ExitCode::SUCCESS
            }
            Err(message) => {
                eprintln!("{message}");
                ExitCode::from(2)
            }
        };
    }
    run_application()
}
fn run_application() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "serve") {
        if args.len() != 1 {
            eprintln!("MCP サーバーを起動するには、serve だけを指定してください。");
            return ExitCode::from(2);
        }
        let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        else {
            eprintln!("MCPサーバーを起動できません。");
            return ExitCode::from(2);
        };
        return match runtime.block_on(godd_unslop::rpc::serve()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(2)
            }
        };
    }
    match run(args) {
        Ok(code) => ExitCode::from(code),
        Err(message) => {
            eprintln!("{message}");
            ExitCode::from(2)
        }
    }
}

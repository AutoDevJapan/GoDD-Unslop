use godd_unslop::format_prose;

#[test]
fn formats_known_wording_and_is_idempotent() {
    let source = "設定の確認を行いました。3回失敗した場合だけ、再送します。\r\n\r\nアプリの2.4.1版です。次の資料はWindows版と改訂第3版です。\r\n";
    let expected = "設定を確認しました。3回失敗した場合だけ、再送します。\r\n\r\nアプリのバージョン2.4.1です。次の資料はWindows版と改訂第3版です。\r\n";
    let formatted = format_prose(source).unwrap();
    assert_eq!(formatted, expected);
    assert_eq!(format_prose(&formatted).unwrap(), formatted);
}

#[test]
fn preserves_code_quotes_links_and_structured_data() {
    for source in [
        "「確認を行いました」",
        "“確認を行いました”と書いてあります。",
        "著者は'確認を行いました'と書きました。",
        "「前の段落です。\n\n確認を行いました。」と書いてあります。",
        "インライン <code>確認を行いました。</code> の例です。",
        "インライン <code><samp>値</samp>確認を行いました。</code> の例です。",
        "答えは <q>確認を行いました。</q> でした。",
        "答えは &ldquo;確認を行いました。&rdquo; でした。",
        "&ldquo;例は `&rdquo;` です。確認を行いました。&rdquo;",
        "答えは &#8220;確認を行いました。&#8221; でした。",
        "&ldquo;例 <!-- &rdquo; --> 確認を行いました。&rdquo;",
        "&ldquo;例 &ldquo;引用&rdquo; 確認を行いました。&rdquo;",
        "“確認を行いました。&rdquo;",
        "<q>例 <!-- </q> --> 確認を行いました。</q>",
        "`確認を行いました`",
        "[確認を行いました](https://example.org/)",
        "> 確認を行いました。\r\n",
        "```text\r\n確認を行いました。\r\n```",
        r#"{"text":"確認を行いました。"}"#,
        "{\"text\":\"\\\"確認を行いました。\\\"\"}\n{\"text\":\"次の行\"}\n",
        "text: 確認を行いました。\ncount: 1\n",
        "# configuration\ntext: 確認を行いました。\ncount: 1\n",
        "# 設定\n報告:\n  本文: 確認を行いました。\n  件数: 1\n",
        "id,text\n1,確認を行いました。",
        "id,note,text\n1,\"東京, 日本\",確認を行いました。",
        "id,note,text\n1,\"東京\n日本\",確認を行いました。",
        "- text: 確認を行いました。\n- text: 保存を行いました。",
        "---\n- text: 確認を行いました。\n...\n",
        "--- # 設定\n- text: 確認を行いました。\n...",
        "%YAML 1.2 # 設定\n---\ntext: 確認を行いました。\n",
        "\"本文\": 確認を行いました。\n件数: 1\n",
        "\"owner \\\"primary\\\"\": 確認を行いました。\n件数: 1\n",
        "1,確認を行いました。",
        "<div>確認を行いました。</div>",
        "branch/アプリの2.4.1版/test",
        "確認を行う必要はありません。",
        "安全性の**確認を行いました**。",
        "製品の1.2.3版数です。",
        "請求額の計算と設定の確認を行いました。",
        "請求額の計算と\n設定の確認を行いました。",
        "請求額の計算と、テストを行いました。",
        "明日は **アプリの2.4.1版**2件を扱います。",
        "保存しました。",
    ] {
        assert_eq!(format_prose(source).unwrap(), source);
    }
}

#[test]
fn output_never_exceeds_the_format_input_limit() {
    let line = "このアプリの2.4.1版です。\n";
    let source = format!(
        "{line}{}",
        "A".repeat(godd_unslop::MAX_FORMAT_BYTES - line.len())
    );
    assert_eq!(format_prose(&source).unwrap(), source);
}

#[test]
fn a_note_heading_does_not_hide_the_following_prose() {
    let source = "Note: 確認を行いました。\n\nテストを行いました。";
    assert_eq!(
        format_prose(source).unwrap(),
        "Note: 確認しました。\n\nテストしました。"
    );
}

#[test]
fn replaces_only_editable_text_around_inline_code() {
    assert_eq!(
        format_prose("`<q>` の後で確認を行いました。").unwrap(),
        "`<q>` の後で確認しました。"
    );
    let source = "確認を行いました。`確認を行いました` はコードの例です。";
    let result = format_prose(source).unwrap();
    assert_eq!(
        result,
        "確認しました。`確認を行いました` はコードの例です。"
    );
}

#[test]
fn keeps_patch_bytes_in_a_prose_report() {
    let patch = "--- a/report.md\r\n+++ b/report.md\r\n@@ -1 +1 @@\r\n-確認を行いました。\r\n+点検を行いました。\r\n";
    let source = format!("テストを行いました。\r\n\r\n{patch}");
    assert_eq!(
        format_prose(&source).unwrap(),
        format!("テストしました。\r\n\r\n{patch}")
    );
    let source = format!("```diff\n{patch}```\n\nテストを行いました。");
    assert_eq!(
        format_prose(&source).unwrap(),
        format!("```diff\n{patch}```\n\nテストしました。")
    );
}

#[cfg(feature = "mcp")]
#[test]
fn cli_formats_stdin_and_files_preserving_bom_and_line_endings() {
    use std::fs::{self, OpenOptions};
    use std::io::Write;
    use std::process::{Command, Stdio};

    let exe = env!("CARGO_BIN_EXE_godd-unslop");
    let path = std::env::temp_dir().join(format!("godd-unslop-format-{}.txt", std::process::id()));
    for prefix in ["", "\u{feff}"] {
        let source = format!("{prefix}設定の確認を行いました。\r\n");
        let expected = format!("{prefix}設定を確認しました。\r\n");
        let mut child = Command::new(exe)
            .args(["format", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(source.as_bytes())
            .unwrap();
        let stdin_output = child.wait_with_output().unwrap();

        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(source.as_bytes()).unwrap();
        drop(file);
        let file_output = Command::new(exe).arg("format").arg(&path).output();
        let input_after = fs::read(&path);
        fs::remove_file(&path).unwrap();
        assert_eq!(input_after.unwrap(), source.as_bytes());

        for (input, output) in [("stdin", stdin_output), ("file", file_output.unwrap())] {
            assert!(
                output.status.success(),
                "{input}, prefix {prefix:?}: {output:?}"
            );
            assert!(
                output.stderr.is_empty(),
                "{input}, prefix {prefix:?}: {output:?}"
            );
            assert_eq!(
                output.stdout,
                expected.as_bytes(),
                "{input}, prefix {prefix:?}"
            );
        }
    }
}

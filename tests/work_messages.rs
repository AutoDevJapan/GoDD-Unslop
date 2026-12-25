//! Progress reports, review requests and replies: wording the Skill asks for and what `rewrite` keeps.
use godd_unslop::{
    format_prose,
    rewrite::{finish, prepare, run},
    skill,
};
use serde_json::{Value, json};

/// The part of the rewrite prompt before the input JSON.
fn guidance(request: &Value) -> String {
    let prompt = prepare(request).unwrap();
    let (guidance, _) = prompt.split_once("\n入力JSON:\n").unwrap();
    guidance.to_owned()
}

/// Each section of the Skill between a pair of `godd-unslop` markers, with its name.
fn marked_sections(content: &str) -> Vec<(&str, &str)> {
    content
        .split("<!-- godd-unslop:")
        .filter_map(|part| part.split_once(":start -->"))
        .map(|(name, body)| (name, body.trim()))
        .collect()
}

#[test]
fn rewrite_prompt_carries_every_marked_section_of_the_skill() {
    let content = skill::CONTENT.replace("\r\n", "\n");
    let sections = marked_sections(&content);
    for name in ["answer-scope", "report", "review-request", "nuance"] {
        assert!(
            sections.iter().any(|(section, _)| *section == name),
            "{name}"
        );
    }

    let text = "資料の確認について連絡します。";
    let ordinary = guidance(&json!({"text": text}));
    let reply = guidance(&json!({"text": text, "question": "資料の確認は終わりましたか？"}));
    for (name, body) in sections {
        assert!(reply.contains(body), "{name} is missing from a reply");
        // Only a rewrite with the other person's message can drop what it does not ask for.
        assert_eq!(ordinary.contains(body), name != "answer-scope", "{name}");
    }
}

/// Wording that readers asked for in the issues. The Skill shows it, and `format` leaves it alone.
#[test]
fn requested_wording_stays_in_the_skill_and_passes_the_formatter() {
    for wording in [
        "本文の確認は済みです。",
        "只今、添付資料を確認しています。",
        "手順書では、登録には管理者の権限が必要です。自分のアカウントは閲覧専用だったので、登録は試していません。",
        "登録ボタンを押すと『管理者の権限が必要です』と表示され、登録できませんでした。",
        "今のアカウントでは登録できません。",
        "資料を修正して、共有フォルダに入れました。",
        "レビューをお願いします！",
        "資料Aの再レビューをお願いします！",
        "Cでエラーにならないのは、変更後に作られた環境だからだと思います。",
        "一応、エラーの修正はDに入れました！",
        "受け入れ条件を1件ずつ実装と見比べて、漏れを9件見つけて修正しました。",
        "後から漏れが9件見つかり、作業を2件追加して修正しました。",
        "PBI#12 のうち、SBI#34 の修正は MR!56 でレビュー待ちです",
        "HMACキー",
        "署名に使う private key は登録済みですか？",
        "モックAPI",
        "設定画面に『通知先』の項目がありません",
        "商品情報を管理画面に入力する作業は、どなたにお願いすればいいですか？",
        "現在の会社SSOでログインすると、追加認証を済ませても、登録画面では認証済みと判定されません。",
        "新刊の一覧画面でボタンを押すと、商品の詳細画面が開きます。",
        "30分間操作がないと閲覧が止まるように修正しました",
        "最初のページの表示速度が速くなるように改善しました",
    ] {
        assert!(skill::CONTENT.contains(wording), "{wording}");
        assert_eq!(format_prose(wording).unwrap(), wording);
    }
}

#[test]
fn ticket_types_can_be_added_while_links_quotes_and_closing_syntax_stay() {
    let original = "#12 の #34 は !56 でレビュー待ちです。\n\nコミットには `Closes #34` と書きました。\n\n担当者は「#34 を先に見ます」と話しています。\n\nhttps://example.com/issues/34";
    let revised = original.replacen(
        "#12 の #34 は !56",
        "PBI#12 のうち、SBI#34 の修正は MR!56",
        1,
    );
    let request = json!({
        "text": original,
        "context": {"company_style": "番号の前にチケットの種類を付ける。"}
    });
    assert_eq!(
        finish(&request, &revised).unwrap()["rewritten_text"],
        revised
    );
    for (before, after) in [
        ("`Closes #34`", "`Closes SBI#34`"),
        ("「#34 を先に見ます」", "「SBI#34 を先に見ます」"),
        ("issues/34", "issues/SBI34"),
    ] {
        assert!(
            finish(&request, &revised.replace(before, after)).is_err(),
            "{before} -> {after}"
        );
    }
}

#[test]
fn key_names_keep_the_notation_chosen_for_each_term() {
    let text = "HMACキーと private key は登録済みですか？";
    assert_eq!(format_prose(text).unwrap(), text);

    let request = json!({"text": text, "preserve": ["HMACキー", "private key"]});
    let revised = "監査に使うHMACキーと、署名に使う private key は登録済みですか？";
    assert_eq!(
        finish(&request, revised).unwrap()["rewritten_text"],
        revised
    );
    for (before, after) in [
        ("HMACキー", "HMAC key"),
        ("private key", "privateキー"),
        ("private key", "秘密キー"),
        ("private key", "secret access key"),
    ] {
        assert!(
            finish(&request, &revised.replace(before, after)).is_err(),
            "{before} -> {after}"
        );
    }
}

fn rewrite(request: Value) -> String {
    let result = run(&request).unwrap();
    assert_eq!(result["status"], "rewritten", "{result}");
    let rewritten = result["rewritten_text"]
        .as_str()
        .unwrap()
        .replace("\r\n", "\n");
    eprintln!(
        "--- {}\n=> {rewritten}\n",
        request["text"].as_str().unwrap()
    );
    rewritten
}

fn assert_has(text: &str, expected: &[&str]) {
    for phrase in expected {
        assert!(text.contains(phrase), "missing {phrase}: {text}");
    }
}

fn assert_lacks(text: &str, unexpected: &[&str]) {
    for phrase in unexpected {
        assert!(!text.contains(phrase), "unexpected {phrase}: {text}");
    }
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn real_progress_separates_finished_ongoing_and_untried_work() {
    let partly_done = rewrite(json!({
        "text": "案内ページの本文を確認しています。添付資料も確認しています。",
        "context": {"situation": "本文の確認は終わった。添付資料は確認の途中。"}
    }));
    assert_has(&partly_done, &["只今", "添付資料"]);
    assert!(
        ["確認しました", "済み", "終わ"]
            .iter()
            .any(|done| partly_done.contains(done)),
        "{partly_done}"
    );

    let unknown = rewrite(json!({"text": "資料を確認しています。"}));
    assert_lacks(&unknown, &["確認しました", "済み", "只今"]);

    let habit = rewrite(json!({"text": "毎週、在庫の数を確認しています。"}));
    assert_has(&habit, &["毎週", "確認しています"]);
    assert_lacks(&habit, &["只今"]);

    let untried = rewrite(json!({
        "text": "手順書と設定を確認しました。認証の条件を満たせませんでした。",
        "context": {"situation": "手順書では登録に管理者の権限が必要。書き手のアカウントは閲覧専用で、登録の操作は試していない。"}
    }));
    assert_has(&untried, &["管理者", "試していません"]);
    assert_lacks(
        &untried,
        &[
            "登録できませんでした",
            "登録に失敗",
            "エラー",
            "満たせませんでした",
        ],
    );

    let failed = rewrite(json!({
        "text": "登録ボタンを押しました。「管理者の権限が必要です」と表示されました。登録できませんでした。"
    }));
    assert_has(
        &failed,
        &["「管理者の権限が必要です」", "登録できませんでした"],
    );
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn real_reply_ends_when_the_question_is_answered() {
    let finished = "資料を修正して、共有フォルダに入れました。今後も同じ形式で対応可能です！";
    let result = rewrite(json!({
        "text": finished,
        "question": "資料の誤字を修正して、共有フォルダに入れておいてください。"
    }));
    assert_has(&result, &["共有フォルダ"]);
    assert_lacks(&result, &["今後", "対応可能", "対応でき"]);

    let asked = rewrite(json!({
        "text": finished,
        "question": "資料の誤字を修正して、共有フォルダに入れておいてください。今後も同じ形式で対応できますか？"
    }));
    assert_has(&asked, &["共有フォルダ", "今後", "同じ形式"]);

    let unable = rewrite(json!({
        "text": "はい、その件です。手順書を確認したところ、登録には管理者の権限が必要でした。今のアカウントでは登録できません。管理者の方をご紹介いただけますか？",
        "question": "今日、新しい商品を登録できますか？できるかどうかだけ教えてください。"
    }));
    assert!(
        unable
            .split_inclusive('。')
            .next()
            .unwrap()
            .contains("でき"),
        "{unable}"
    );
    assert_lacks(&unable, &["はい", "その件", "紹介"]);

    let pointed_out = rewrite(json!({
        "text": "すみません、Aだけの依頼だったのに、Bも変更してしまいました。\nレビューで最新版にそろえるように言われて変更しましたが、先に確認するべきでした。\n\nCでエラーにならないのは、変更後に作られた環境だからだと思います。\n別の担当者の環境でも、昨夜同じエラーが起きていました。\n修正はDに入れました。",
        "question": "Aだけの依頼だったのに、Bも変更されています。Cではエラーにならないのですが、なぜですか？",
        "context": {"channel": "chat", "recipient": {"relation": "peer"}}
    }));
    assert_has(&pointed_out, &["変更後に作られた環境", "D"]);
    assert_lacks(
        &pointed_out,
        &["すみません", "べきでした", "言われ", "別の担当者", "Aだけ"],
    );

    let customer = rewrite(json!({
        "text": "納品が2日遅れており、申し訳ございません。弊社の在庫確認の漏れが原因でした。商品は明日の午前に届きます。",
        "question": "納品が2日遅れています。いつ届きますか？",
        "context": {"channel": "email", "recipient": {"relation": "external"}}
    }));
    assert_has(&customer, &["申し訳", "明日の午前", "在庫確認"]);
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn real_review_request_asks_only_for_the_review() {
    let checked = "一覧の表示順を修正しました。自動チェックは通過済みです。レビューをお願いします";
    let request = rewrite(json!({
        "text": checked,
        "context": {
            "channel": "chat",
            "purpose": "レビューの依頼だけを伝える",
            "situation": "チームには、自動チェックを通してからレビューを頼む取り決めがある。明日の会議で紹介する予定。"
        }
    }));
    assert_has(
        &request,
        &["一覧の表示順を修正しました", "レビューをお願いします"],
    );
    assert_lacks(
        &request,
        &["自動チェック", "明日", "今日", "早め", "助かります"],
    );

    let without_agreement = rewrite(json!({"text": checked}));
    assert_has(&without_agreement, &["自動チェック", "レビュー"]);

    let only_request = rewrite(json!({
        "text": "デモ動画を撮影しました！\n課題のコメントに貼ってあります。\n\n先ほど相談した素材の件は、前回と同じ方法で進めました。\n\n資料Aの再レビューをお願いします！",
        "context": {"channel": "chat", "purpose": "資料Aの再レビューの依頼だけを伝える"}
    }));
    assert_eq!(only_request.trim(), "資料Aの再レビューをお願いします！");

    let failed_check = rewrite(json!({
        "text": "検索条件を追加しました。外部サービスの障害で、連携テストだけ通っていません。レビューをお願いします",
        "context": {
            "channel": "chat",
            "purpose": "レビューの依頼だけを伝える",
            "situation": "チームには、自動チェックを通してからレビューを頼む取り決めがある。"
        }
    }));
    assert_has(&failed_check, &["連携テスト", "レビューをお願いします"]);

    let deadline = rewrite(json!({
        "text": "問い合わせ画面の文言を修正しました。明日の12時までにレビューをお願いします。",
        "context": {"channel": "chat", "purpose": "レビューの依頼だけを伝える"}
    }));
    assert_has(&deadline, &["明日の12時まで", "レビュー"]);
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn real_retrospective_names_the_action_in_the_order_it_happened() {
    let result = rewrite(json!({
        "text": "## Keep\n\n担当の作業を閉じた後でしたが、条件と合わない動きが9件見つかり、期間中に修正できました。\n今後も続けて、次は作業を閉じる前に行います。\n\n## Problem\n\n受け入れ条件の漏れに気づくのが遅れました。\n9件の漏れが見つかったのは、レビュー会の前日でした。",
        "context": {
            "document_type": "KPTの振り返り",
            "situation": "受け入れ条件を1件ずつ実装と見比べて漏れを見つけた。次の期間も、作業を閉じる前に同じ確認をする。作業を閉じるときは受け入れ条件を確認していなかった。"
        }
    }));
    let (keep, problem) = result.split_once("\n## Problem\n").expect(&result);
    assert_has(keep, &["受け入れ条件", "9件", "閉じる前"]);
    assert_has(problem, &["受け入れ条件", "9件"]);
    assert_lacks(
        &result,
        &["今後も続けて", "前日でした", "気づくのが遅れ", "後でしたが"],
    );
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn real_recurring_report_keeps_the_previous_layout() {
    let result = rewrite(json!({
        "text": "4月10日の記録です。資料の修正に2時間、定例会議に1時間、問い合わせ対応に30分かかりました。",
        "context": {
            "document_type": "定例の作業報告",
            "channel": "chat",
            "situation": "Slackに載せる。親投稿とスレッド返信に分ける。",
            "reference_examples": ["## 親投稿\n\n4/3 報告\n\n## スレッド返信\n\n資料作成: 1.0h\n打ち合わせ: 0.5h"]
        }
    }));
    let (parent, reply) = result.split_once("\n## スレッド返信\n").expect(&result);
    assert_eq!(parent.trim(), "## 親投稿\n\n4/10 報告", "{result}");
    let lines: Vec<_> = reply
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(lines.len(), 3, "{reply}");
    for (line, hours) in lines.iter().zip(["2.0h", "1.0h", "0.5h"]) {
        assert!(line.trim_end().ends_with(&format!(": {hours}")), "{reply}");
    }
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn real_names_follow_the_reader_and_the_source() {
    let tickets = rewrite(json!({
        "text": "#12 の #34 は !56 でレビュー待ちです。#99 も対応中です。",
        "context": {
            "company_style": "番号の前にチケットの種類を付ける。",
            "situation": "#12 は PBI、#34 は SBI、!56 は MR。#99 の種類は分からない。"
        }
    }));
    assert_has(&tickets, &["PBI#12", "SBI#34", "MR!56", "#99"]);
    assert_lacks(&tickets, &["PBI#99", "SBI#99", "MR#99"]);

    let keys = rewrite(json!({"text": "HMACキーと private key は登録済みですか？"}));
    assert_has(&keys, &["HMACキー", "private key"]);

    let guide = rewrite(json!({
        "text": "署名用キーは登録済みですか？",
        "context": {"situation": "読み手が開く手順書の項目名は private key。"}
    }));
    assert_has(&guide, &["private key"]);
    assert_lacks(&guide, &["署名用キー", "秘密"]);

    let mock = rewrite(json!({
        "text": "模擬APIを使って、画面の動きを確認できました。",
        "context": {"audience": "開発チーム"}
    }));
    assert_has(&mock, &["モックAPI"]);

    let screen = rewrite(json!({
        "text": "一覧のボタンを押すと、詳細が開きます。",
        "context": {"situation": "商品サイトの新刊の一覧画面の説明。開くのは商品の詳細画面。"}
    }));
    assert_has(&screen, &["新刊の一覧画面", "商品の詳細画面"]);

    let unknown_screen = rewrite(json!({
        "text": "一覧のボタンを押すと、詳細が開きます。",
        "context": {"situation": "商品サイトには新刊、無料作品、特集の一覧画面がある。どの画面の説明かは分からない。"}
    }));
    assert_lacks(&unknown_screen, &["新刊", "無料作品", "特集"]);
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn real_change_report_says_what_changed_without_guessing() {
    let stopped = rewrite(json!({
        "text": "操作がないときの処理を直しました。",
        "context": {"situation": "30分間操作がないと閲覧が止まるようにした。"}
    }));
    assert_has(&stopped, &["30分", "閲覧が止まる"]);
    assert_lacks(&stopped, &["直しました"]);

    let faster = rewrite(json!({
        "text": "最初の表示を速くしました。",
        "context": {"situation": "最初のページの表示速度を改善した。"}
    }));
    assert_has(&faster, &["最初のページ", "改善"]);
    assert_lacks(&faster, &["速くしました"]);

    let unknown = rewrite(json!({"text": "一覧の処理を直しました。"}));
    assert_has(&unknown, &["一覧の処理"]);
    assert_lacks(&unknown, &["30分", "表示速度", "表示順"]);
}

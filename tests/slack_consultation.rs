use godd_unslop::rewrite::{finish, prepare, run};
use pulldown_cmark::{Event, Parser, Tag, html};
use regex::Regex;
use serde_json::{Value, json};

const COMPARISON: &str = concat!(
    "集計結果の共有方法を決めたいです。今は数字が必要になるたびに担当者に聞いています。",
    "A案はメールにCSVを添付します。すぐに始められますが、更新のたびに手動で送ります。",
    "B案は共有フォルダーにCSVを置きます。各自で見られますが、閲覧権限の管理が必要です。",
    "C案はダッシュボードで公開します。期間を絞り込めますが、開発に2週間かかります。",
    "来週から使いたいので、僕はB案がよいと思います。B案で進めてもいいですか？",
);

const ORIGINAL_WITH_HEADING: &str = concat!(
    "経理の週次レポートをどこに保存するか、相談したいです。現状はメール添付から最新版を探しています。\n\n",
    "## 比較\n\n",
    "- A案は共有ドライブです。さっそく置けますが、閲覧権限の点検が必要です。\n",
    "- B案は社内ポータルです。更新履歴を見られますが、登録に3日かかります。\n\n",
    "来週から使いたいので、私はA案を勧めます。来週はA案で進めてもいいですか？",
);

fn start_approval_request() -> Value {
    serde_json::from_str(include_str!(
        "../docs/guide-examples/slack-start-approval-request.json"
    ))
    .unwrap()
}

fn slack_thread_request(text: &str) -> Value {
    json!({
        "text": text,
        "context": {
            "channel": "chat",
            "situation": "Slackに載せる。親投稿とスレッド返信に分ける。"
        }
    })
}

#[test]
fn rewrite_uses_the_skills_consultation_guidance() {
    let request: Value = serde_json::from_str(include_str!(
        "../docs/guide-examples/slack-consultation-request.json"
    ))
    .unwrap();
    let prompt = prepare(&request).unwrap();
    let (guidance, payload) = prompt.split_once("\n入力JSON:\n").unwrap();
    let recipient = godd_unslop::skill::recipient_guidance();
    assert!(guidance.contains(&recipient));
    for rule in [
        "親投稿だけで",
        "スレッド返信",
        "相談が必要になった背景",
        "すべての案",
        "長所・短所",
        "その理由",
        "答えてほしい",
        "短い連絡",
        "分け方の指定がない相談",
        "元の投稿の形を保つ",
        "例文は構成の参考",
        "見出しの行",
        "前後の空行",
    ] {
        assert!(
            recipient.contains(rule),
            "missing consultation guidance: {rule}"
        );
    }
    assert!(!guidance.contains("通知の再試行設定"));
    assert_eq!(serde_json::from_str::<Value>(payload).unwrap(), request);

    let mut scoped_request = request;
    scoped_request["question"] = json!("各案の違いと、相手に何を確認したいかを教えてください。");
    let scoped_prompt = prepare(&scoped_request).unwrap();
    let (scoped_guidance, payload) = scoped_prompt.split_once("\n入力JSON:\n").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(payload).unwrap(),
        scoped_request
    );
    for rule in [
        "相手に答えてほしい質問はスレッド返信の最後に置いてください。",
        "呼び出し側に不足情報を尋ねる質問は、改稿本文にも本文の外にも加えないでください。",
    ] {
        assert!(guidance.contains(rule), "{rule}");
        assert!(scoped_guidance.contains(rule), "{rule}");
    }
}

#[test]
fn start_approval_guidance_applies_to_a_single_chat_post() {
    let mut request = start_approval_request();
    for scoped in [false, true] {
        if scoped {
            request["question"] = json!(
                "内部方式と呼び出し側の着手について、何を提案し、なぜ先に着手できるか、相手に何を尋ねたいかを残してください。"
            );
        }
        let prompt = prepare(&request).unwrap();
        let (guidance, _) = prompt.split_once("\n入力JSON:\n").unwrap();
        assert!(guidance.contains("一投稿でも、提案を先に述べ"));
        assert!(guidance.contains("判断に必要な条件と着手できる理由を一文でつなぎ"));
        assert!(guidance.contains("最後に着手してよいかを尋ねてください"));
    }
}

fn has_ordered_start_approval(text: &str) -> bool {
    let sentences: Vec<_> = text
        .split_inclusive(['。', '？', '?'])
        .map(str::trim)
        .filter(|sentence| !sentence.is_empty())
        .collect();
    let has = |text: &str, words: &[&str]| words.iter().any(|word| text.contains(word));
    let Some(reason) = sentences.iter().position(|sentence| {
        sentence.contains("公開関数")
            && has(sentence, &["同じ", "共通", "変わら"])
            && has(sentence, &["現行の設定", "現在の設定", "今の設定"])
            && has(sentence, &["ので", "ため", "から"])
    }) else {
        return false;
    };
    let earlier = &sentences[..reason];
    let approval = sentences.iter().position(|sentence| {
        has(sentence, &["着手", "始め"])
            && has(sentence, &["いい", "よい", "よろしい", "問題", "大丈夫"])
            && sentence.trim_end_matches(['。', '？', '?']).ends_with('か')
    });
    earlier.iter().any(|sentence| {
        has(sentence, &["内部", "共通処理の方式"]) && has(sentence, &["別", "並行", "後で"])
    }) && earlier.iter().any(|sentence| {
        sentence.contains("呼び出し側")
            && sentence.contains("実装")
            && has(sentence, &["先に", "先行"])
    }) && approval.is_some_and(|approval| reason < approval && approval + 1 == sentences.len())
}

#[test]
fn start_approval_example_requires_the_reason_before_the_question() {
    let proposal = "内部方式の判断は別に進め、呼び出し側の実装は先に始めたいです。";
    let reason = "どちらの方式でも同じ公開関数を使うので、現行の設定で実装を始められます。";
    let approval = "呼び出し側の実装に先に着手してもいいですか？";
    assert!(has_ordered_start_approval(&format!(
        "{proposal}\n{reason}\n{approval}"
    )));
    assert!(!has_ordered_start_approval(&format!(
        "{approval}\n{proposal}\n{reason}"
    )));
    let unlinked = "どちらの方式でも同じ公開関数を使います。現行の設定で実装を始められます。";
    assert!(!has_ordered_start_approval(&format!(
        "{proposal}\n{unlinked}\n{approval}"
    )));
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn slack_start_approval_keeps_the_proposal_reason_and_question_in_one_post() {
    let result = run(&start_approval_request()).unwrap();
    let text = result["rewritten_text"].as_str().unwrap();
    assert!(
        !text
            .lines()
            .any(|line| matches!(line.trim(), "## 親投稿" | "## スレッド返信")),
        "{text}"
    );
    assert!(has_ordered_start_approval(text), "{text}");
    eprintln!("{text}");
}

#[test]
fn split_rewrite_keeps_the_original_heading_and_its_spacing_protected() {
    let (_, details) = ORIGINAL_WITH_HEADING.split_once('。').unwrap();
    let valid = format!(
        "## 親投稿\n\n経理の週次レポートの保存先について相談です。\n\n## スレッド返信\n\n{details}"
    );
    let request = slack_thread_request(ORIGINAL_WITH_HEADING);
    let output = finish(&request, &valid).unwrap();
    assert_eq!(output["rewritten_text"], valid);

    for rejected in [
        valid.replace("\n## 比較\n", "\n### 比較\n"),
        valid.replace("\n\n## 比較", "\n## 比較"),
        valid.replace("## 比較\n\n", "## 比較\n"),
        valid.replace("## 比較\n\n", ""),
    ] {
        assert_eq!(
            finish(&request, &rejected).unwrap_err().to_string(),
            "保護した表記・保持語が変わったため改稿を採用できません。",
            "{rejected}"
        );
    }
}

#[test]
fn split_rewrite_keeps_root_tables_in_both_modes() {
    let post_headers = "## 親投稿\n\n通知の再試行回数を相談したいです。\n\n## スレッド返信\n\n";
    let mut failures = Vec::new();
    for cell in ["再試行なし", "再試行なし<br>要対応"] {
        let original = format!(
            "通知の再試行回数を相談したいです。\n\n| 対象 | 現状 |\n| --- | --- |\n| 通知 | {cell} |\n\nB案で進めてもいいですか？"
        );
        let rewritten = format!("{post_headers}{original}");
        for scoped in [false, true] {
            let mut request = slack_thread_request(&original);
            if scoped {
                request["question"] = json!("再試行の現状と、相手に答えてほしいことは何ですか？");
            }
            for situation in [
                "Slackに載せる。親投稿とスレッド返信に分ける。",
                "Slackの親投稿とスレッド返信の2つに分けてください。",
                "親投稿とスレッド返信に分けていただけますか？",
                "今回は、親投稿とスレッド返信に分けて書いてください！",
                "前回は1投稿にまとめましたが、今回は親投稿とスレッド返信に分けてください。",
                "以前は一つの投稿にしていましたが、親投稿とスレッド返信に分けていただけますか？",
                "これまでは一投稿で共有していましたけれど、親投稿とスレッド返信に分けてください。",
                "親投稿とスレッド返信には分けないでください。訂正します。今回は親投稿とスレッド返信に分けてください。",
            ] {
                request["context"]["situation"] = json!(situation);
                match finish(&request, &rewritten) {
                    Ok(output) => assert_eq!(output["rewritten_text"], rewritten),
                    Err(error) => {
                        failures.push(format!("scoped={scoped}, {cell}, {situation}: {error}"))
                    }
                }
            }
            for situation in [
                "Slackの親投稿とスレッド返信に分けないでください。",
                "前回はSlackの親投稿とスレッド返信に分けて、今回は1投稿にまとめてください。",
                "前回はSlackの親投稿とスレッド返信に分ける。今回は分けないでください。",
                "以前は親投稿とスレッド返信に分けていました。",
                "親投稿とスレッド返信に分けてください。訂正します。今回は一つの投稿にまとめます。",
                "親投稿とスレッド返信に分けてください。訂正します。今回は分けないでください。",
                "親投稿とスレッド返信に分けてください。訂正します。親投稿とスレッド返信には分けないでください。",
                "前回の指定は「親投稿とスレッド返信に分ける」でした。",
                "Slackの相談です。親投稿とスレッド返信に分ける？",
                "Slackの相談です。親投稿とスレッド返信に分割しますか。",
            ] {
                request["context"]["situation"] = json!(situation);
                assert!(finish(&request, &original).is_ok(), "{situation}");
                if finish(&request, &rewritten).is_ok() {
                    failures.push(format!(
                        "unexpected split, scoped={scoped}, {cell}, {situation}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn current_single_post_correction_rejects_thread_wrappers_without_tables() {
    let text = "通知の再試行について相談です。B案で進めてもいいですか？";
    let mut request = slack_thread_request(text);
    let split = "## 親投稿\n\n通知の再試行について相談です。\n\n## スレッド返信\n\nB案で進めてもいいですか？";
    for scoped in [false, true] {
        if scoped {
            request["question"] = json!("通知について、相手に答えてほしいことを教えてください。");
        }
        for situation in [
            "前回は親投稿とスレッド返信に分けましたが、今回は一投稿にまとめてください。",
            "前回はSlackの親投稿とスレッド返信に分ける。今回は分けないでください。",
            "親投稿とスレッド返信に分けてください。訂正します。今回は分けないでください。",
            "Slackに載せます。投稿は一つにまとめてください。",
            "Slackの相談です。親投稿とスレッド返信に分ける？",
            "前回の指定は「親投稿とスレッド返信に分ける」でした。",
        ] {
            request["context"]["situation"] = json!(situation);
            assert!(finish(&request, text).is_ok(), "{scoped}, {situation}");
            assert!(finish(&request, split).is_err(), "{scoped}, {situation}");
        }
    }
}

#[test]
fn a_split_instruction_refers_to_the_post_and_the_current_request() {
    let text = "通知の再試行について相談です。B案で進めてもいいですか？";
    let split = "## 親投稿\n\n通知の再試行について相談です。\n\n## スレッド返信\n\nB案で進めてもいいですか？";
    let mut request = slack_thread_request(text);
    for (situation, allow_split) in [
        (
            "親投稿とスレッド返信に分けてください。CSVは、分けないでください。",
            true,
        ),
        (
            "親投稿とスレッド返信に分けてください。CSVは分割しないでください。",
            true,
        ),
        (
            "以前は、チームの方針にしたがって親投稿とスレッド返信に分ける運用でした。",
            false,
        ),
        (
            "以前は一投稿でしたが親投稿とスレッド返信に分けてください。",
            true,
        ),
        (
            "親投稿とスレッド返信に分けてください。今回は、分けないでください。",
            false,
        ),
        (
            "親投稿とスレッド返信に分けてください。投稿は、分割しないでください。",
            false,
        ),
    ] {
        request["context"]["situation"] = json!(situation);
        assert_eq!(finish(&request, split).is_ok(), allow_split, "{situation}");
    }
}

#[test]
fn a_description_of_an_unsplit_post_does_not_cancel_a_split_request() {
    let mut request =
        slack_thread_request("通知の再試行について相談です。B案で進めてもいいですか？");
    let split = "## 親投稿\n\n通知の再試行について相談です。\n\n## スレッド返信\n\nB案で進めてもいいですか？";
    let mut mismatches = Vec::new();
    for (tail, should_split) in [
        ("ただ、分けないほうがよいという意見もありました。", true),
        ("ただ、分けない運用のチームもあります。", true),
        ("分けない案も前回は検討しました。", true),
        ("分けない場合の例も添えます。", true),
        ("分割しない場合の例も添えます。", true),
        ("分けないでほしいという意見もありました。", true),
        ("やはり分けないでください。", false),
        ("やはり、分割はしないでいただけますか？", false),
        ("今回は分けずにお願いします。", false),
        ("今回は分ける必要はありません。", false),
        ("投稿は分けない。", false),
    ] {
        request["context"]["situation"] =
            json!(format!("親投稿とスレッド返信に分けてください。{tail}"));
        if finish(&request, split).is_ok() != should_split {
            mismatches.push(tail);
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}

#[test]
fn a_correction_can_introduce_or_follow_the_subject_of_the_post() {
    let mut request =
        slack_thread_request("通知の再試行について相談です。B案で進めてもいいですか？");
    let split = "## 親投稿\n\n通知の再試行について相談です。\n\n## スレッド返信\n\nB案で進めてもいいですか？";
    let mut mismatches = Vec::new();
    for (tail, allow_split) in [
        ("いえ、分けないでください。", false),
        ("すみません、分けないでください。", false),
        ("あ、分けないでください。", false),
        ("このメッセージは、やはり分けないでください。", false),
        ("今回の相談は分けないでください。", false),
        ("いや、やっぱり分けないでください。", false),
        ("ごめんなさい、今回は分割しないでください。", false),
        ("すみません、添付は、やはり分けないでください。", true),
        ("あ、CSVは分割しないでください。", true),
        ("いえ、分けない案もあったという話です。", true),
    ] {
        request["context"]["situation"] =
            json!(format!("親投稿とスレッド返信に分けてください。{tail}"));
        if finish(&request, split).is_ok() != allow_split {
            mismatches.push(tail);
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}

#[test]
fn split_corrections_allow_polite_endings_but_not_reports_or_other_subjects() {
    let mut request =
        slack_thread_request("通知の再試行について相談です。B案で進めてもいいですか？");
    let split = "## 親投稿\n\n通知の再試行について相談です。\n\n## スレッド返信\n\nB案で進めてもいいですか？";
    let mut mismatches = Vec::new();
    for tail in [
        "分けなくていいです。",
        "分けなくて大丈夫です。",
        "分割しなくてかまいません。",
        "分けないでくださいね。",
        "分けないでおいてください。",
        "分けないままにしてください。",
        "分けるのではなく、一つにまとめてください。",
        "分けないでもらえると助かります。",
        "分けない方向でお願いします。",
        "分けずに一つにまとめてください。",
        "分けないでいただけると助かります。",
        "分けないでもらえますでしょうか？",
        "分けないほうがいいです。",
    ] {
        for adverb in ["", "やはり"] {
            let situation = format!("親投稿とスレッド返信に分けてください。{adverb}{tail}");
            request["context"]["situation"] = json!(situation);
            if finish(&request, split).is_ok() {
                mismatches.push(situation);
            }
        }
    }
    for (tail, allow_split) in [
        ("えっと、分けないでください。", false),
        ("いえ　分けないでください。", false),
        ("念のため、分けないでください。", false),
        ("読みやすさを考えて、分けないでください。", false),
        ("Slackの投稿は分けないでください。", false),
        ("二つに分けないでください。", false),
        ("分けないでいいです。", false),
        ("分割は不要です。", false),
        ("CSVの場合、分けないでください。", true),
        ("添付ファイルについて、分けないでください。", true),
        ("同僚から、分けないでほしい、と言われました。", true),
        ("分けないでほしい、と言われました。", true),
        ("CSVについて、分けないでください。", true),
        ("表の件、分けないでください。", true),
        ("添付ファイルのほう、分けないでください。", true),
        ("見出しの段落、分けないでください。", true),
        ("添付は二つに分けないでください。", true),
        ("分けないでください、とのことです。", true),
        ("分けないでください、とりあえず今回はこれで。", false),
        ("分けないでください、という意見もありました。", true),
        ("分けないで、と担当者から聞きました。", true),
        ("分けないで、と私は思います。", false),
        ("今回のメッセージは、二つに分けないでください。", false),
        ("念のため、添付については二つに分けないでください。", true),
        ("すみません、分けないでください、お願いします。", false),
        ("失礼しました、分けないでください。", false),
        ("いえ、分けなくてけっこうです。", false),
        ("すみません、やっぱり分けないことにしました。", false),
        ("やっぱり分割はやめてください。", false),
        ("えっと、CSVは、分けなくて大丈夫です。", true),
        ("添付を、分割しない方向でお願いします。", true),
        ("分けない場合の文面も見たいです。", true),
        ("分けないでくださいと同僚が言いました。", true),
        ("分けないでくださいと以前は説明しました。", true),
        ("分けないでくださいと説明しました。", true),
        ("分けなくていいという意見を紹介します。", true),
        ("分けない方向で検討した資料を添付します。", true),
        ("分けずに貼った例をご確認ください。", true),
        ("分けずに一投稿にまとめてください。", false),
        ("分けないようにしてください。", false),
        ("分割する必要はありません。", false),
        ("分けないほうがよいという意見もあります。", true),
        ("分けないで済む場合もあります。", true),
        ("分けない案も検討してください。", true),
        ("分けずに投稿した例もあります。", true),
    ] {
        let situation = format!("親投稿とスレッド返信に分けてください。{tail}");
        request["context"]["situation"] = json!(situation);
        if finish(&request, split).is_ok() != allow_split {
            mismatches.push(situation);
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}

#[test]
fn a_layout_change_distinguishes_prefaces_topics_and_reported_requests() {
    let mut request =
        slack_thread_request("通知の再試行について相談です。B案で進めてもいいですか？");
    let split = "## 親投稿\n\n通知の再試行について相談です。\n\n## スレッド返信\n\nB案で進めてもいいですか？";
    let mut mismatches = Vec::new();
    let original = "親投稿とスレッド返信に分けてください。";
    for (tail, expected) in [
        ("申し訳ありません、分けないでください。", false),
        ("度々すみません、分けないでください。", false),
        ("見やすさを考えて、分けないでください。", false),
        ("あの、分けないでください。", false),
        ("すいません、分けないでください。", false),
        ("ごめん、やっぱり分けないで。", false),
        ("恐れ入りますが、分けないでください。", false),
        ("すみませんが、分けないでください。", false),
        ("お手数ですが、分けないでください。", false),
        ("念のためですが、分けないでください。", false),
        ("今回も、分けないでください。", false),
        ("スレッドには分けないでください。", false),
        ("何度も申し訳ございませんが、分割しないでください。", false),
        ("掲載先の都合で、分けないでください。", false),
        ("分けないでほしい、と同僚に言われました。", true),
        ("分けないで、と頼まれました。", true),
        (
            "分けないで、と山田さんから言われましたが、今回は分けてください。",
            true,
        ),
        ("分けないで、と上司から頼まれました。", true),
        ("分けないで、との依頼がありました。", true),
        ("分けないで、と同僚に伝えました。", false),
        ("資料のほうは、分けないでください。", true),
        ("見やすさを考えて、表は分けないでください。", true),
        (
            "申し訳ありませんが、添付ファイルの件、分けないでください。",
            true,
        ),
        ("画像に関して、分けないでください。", true),
        ("念のため、見出しの段落、分けないでください。", true),
        ("お手数ですが、CSVについて、分けないでください。", true),
        ("スレッドの添付は分けないでください。", true),
        ("添付ファイルのことですが、分けないでください。", true),
        ("CSVの件ですが、分けないでください。", true),
        ("表についてですが、分けないでください。", true),
        ("画像に関してですが、分けないでください。", true),
        ("資料のほうですが、分けないでください。", true),
        ("表は見やすさのため、分けないでください。", true),
        ("添付は容量の都合で、分割しないでください。", true),
        ("CSVは重いので、分けないでください。", true),
        ("CSVは別送しますが、分けないでください。", true),
        ("CSVは重いので、投稿は分けないでください。", false),
        ("投稿は見やすさのため、分けないでください。", false),
        ("投稿の件ですが、分けないでください。", false),
        ("Slackの投稿についてですが、分けないでください。", false),
        (
            "投稿の添付ファイルは容量の都合で、分けないでください。",
            true,
        ),
        (
            "投稿は分けますが、添付ファイルについては分けないでください。",
            true,
        ),
        ("添付は分けますが、メッセージは分けないでください。", false),
        ("この相談文は長くなりますが、分けないでください。", false),
        ("恐れ入りますが、今回は添付を分けないでください。", true),
        ("CSVの件ですが、やはり分けないでください。", true),
        ("分けないで、と先方からお願いされました。", true),
        ("分けないで、と私から伝えました。", false),
        ("読みやすさのために、分けないでください。", false),
        ("見やすさ重視で、分けないでください。", false),
        ("申し訳ないけど、分けないでください。", false),
        ("何度もお手数ですが、分けないでください。", false),
        ("何度も申し訳ないですが、分けないでください。", false),
        ("今日は時間がないので、分けないでください。", false),
        ("私も急いでいるので、分けないでください。", false),
        ("相手は忙しいので、分けないでください。", false),
        ("チャンネルは流れが速いので、分けないでください。", false),
        ("添付ファイルですが、分けないでください。", true),
        ("添付のCSVですが、分けないでください。", true),
        ("表ですが、分けないでください。", true),
        ("CSVなんですが、分けないでください。", true),
        ("画像の扱いですが、分けないでください。", true),
        ("表と画像ですが、分けないでください。", true),
        ("スレッドの表ですが、分けないでください。", true),
        ("この投稿の添付ですが、分けないでください。", true),
        ("この投稿ですが、分けないでください。", false),
        ("表は重いので、投稿は分けないでください。", false),
        ("表は重いので、今回は投稿を一つにまとめてください。", false),
        ("今回は一つにまとめてください。", false),
        ("表は重いので、今回は一つにまとめてください。", true),
        ("一つにまとめないでください。", true),
        ("添付ファイルは一つにまとめてください。", true),
        ("表は重いので、今回は表を一つにまとめてください。", true),
        ("一つにまとめる案も出ました。", true),
        ("一つにまとめてほしいと先方が言いました。", true),
        ("一つにまとめてください、と言われました。", true),
        ("今日は時間がないので、CSVは分けないでください。", true),
        ("今日は時間がないので、添付の表は分けないでください。", true),
        ("何度もすみませんが、表を分けないでください。", true),
        ("急で恐縮ですが、投稿を分けないでください。", false),
        ("要点を見せたいので、分けないでください。", false),
        ("添付のPDFは読みやすさのため、分けないでください。", true),
        ("CSVは配布しますが、分けないでください。", true),
        ("図表の見やすさを考えて、分けないでください。", false),
        ("図表は見やすさを考えて、分けないでください。", true),
        ("画像ですが、メッセージは分けないでください。", false),
        ("意図は分かりますが、分けないでください。", false),
        ("ご意図は理解していますが、分けないでください。", false),
        ("発表は終わりましたので、分けないでください。", false),
        ("発表も近いので、分けないでください。", false),
        ("代表は急いでいるので、分けないでください。", false),
        ("公表は来週ですが、分けないでください。", false),
        ("プロファイルは関係ないですが、分けないでください。", false),
        (
            "リンクを貼り忘れてすみませんが、分けないでください。",
            false,
        ),
        (
            "資料を何度も直してすみませんが、分けないでください。",
            false,
        ),
        (
            "画像を差し替えてばかりで恐縮ですが、分けないでください。",
            false,
        ),
        ("コードを貼ると長くなりますが、分けないでください。", false),
        ("図を見ながら読んでほしいので、分けないでください。", false),
        ("表を見ながら読んでほしいので、分けないでください。", false),
        ("リンクを、分けないでください。", true),
        ("添付の表は見やすさのため、分けないでください。", true),
        ("資料を直したので、添付のCSVは分けないでください。", true),
        ("この表は長いですが、分けないでください。", true),
        ("表と画像は長いので、分けないでください。", true),
        ("発表の表は見やすさのため、分けないでください。", true),
        ("プロファイルの画像ですが、分けないでください。", true),
        ("発表は明日ですが、画像を分けないでください。", true),
        ("発表資料は重いので、分けないでください。", true),
        ("比較表は見やすさのため、分けないでください。", true),
        ("集計表ですが、分けないでください。", true),
        ("部下は表も見るので、分けないでください。", false),
        ("先生は資料も読むので、分けないでください。", false),
        ("彼は表も見るので、分けないでください。", false),
        ("社長は資料も読むので、分けないでください。", false),
        (
            "ミルクドリンクは関係ないですが、分けないでください。",
            false,
        ),
        (
            "ホットドリンクは関係ないですが、分けないでください。",
            false,
        ),
        ("ゼネラリストは忙しいので、分けないでください。", false),
        (
            "ファイナリストは緊張しているので、分けないでください。",
            false,
        ),
        ("ヴォーカリストも読むので、分けないでください。", false),
        ("メンバーは表も見るので、分けないでください。", false),
        ("読者は表も見るので、分けないでください。", false),
        ("クライアントは資料も読むので、分けないでください。", false),
        ("取引先は資料も確認するので、分けないでください。", false),
        ("役員は表も見るので、分けないでください。", false),
        ("彼らは資料も読むので、分けないでください。", false),
        ("みんなは画像も見るので、分けないでください。", false),
        ("上長は表も確認するので、分けないでください。", false),
        ("営業部は資料も使うので、分けないでください。", false),
        ("開発部は表も後で確認するので、分けないでください。", false),
        ("彼がこの資料も必要なので、分けないでください。", false),
        ("取引先も表は読むので、分けないでください。", false),
        ("先生が説明用の図も見るので、分けないでください。", false),
        (
            "来場者は画像もダウンロードするので、分けないでください。",
            false,
        ),
        ("鈴木は資料も参照するので、分けないでください。", false),
        ("彼らは資料は読まないので、分けないでください。", false),
        ("彼女は画像も見たいので、分けないでください。", false),
        ("今日は資料も読むので、分けないでください。", false),
        ("先方が必要な表は大きいので、分けないでください。", true),
        ("先方が欲しい表は大きいので、分けないでください。", true),
        ("上司が大事なリストは重いので、分けないでください。", true),
        (
            "先方が必要な画像ファイルは見ながら説明するので、分けないでください。",
            true,
        ),
        (
            "先方が欲しい二つの資料は重いので、分けないでください。",
            true,
        ),
        (
            "営業部が作った表は読むと長いので、分けないでください。",
            true,
        ),
        ("受講者が必要な資料は一つなので、分けないでください。", true),
        ("相手が読みたい資料は大きいので、分けないでください。", true),
        ("彼らが提出した表は見やすいので、分けないでください。", true),
        (
            "担当が確認した資料は読みにくいので、分けないでください。",
            true,
        ),
        (
            "公開用のスライドリンクは一つなので、分けないでください。",
            true,
        ),
        ("ダウンロードリンクは有効なので、分けないでください。", true),
        ("アップロードリンクは一つなので、分けないでください。", true),
        ("私のリストは使いやすいので、分けないでください。", true),
        ("本人の資料は読むと長いので、分けないでください。", true),
        (
            "担当者が必要としている画像は重いので、分けないでください。",
            true,
        ),
        ("今日の資料は長いので、分けないでください。", true),
        ("明日は配布資料は大きいので、分けないでください。", true),
        ("今週は見積書は一枚なので、分けないでください。", true),
        (
            "先方が必要な表は見た目が大事なので、分けないでください。",
            true,
        ),
        ("図表は重いので、分けないでください。", true),
        ("アドレスコードは長いので、分けないでください。", true),
        ("サンプルコードは大切なので、分けないでください。", true),
        ("招待コードは一つなので、分けないでください。", true),
        (
            "ソースコードへのリンクは長いので、分けないでください。",
            true,
        ),
        ("ダウンロードリンクは一つなので、分けないでください。", true),
        ("アップロードリンクですが、分けないでください。", true),
        ("クラウドリンクは一つなので、分けないでください。", true),
        ("スライドリンクは短いので、分けないでください。", true),
        ("コードリンクは一つなので、分けないでください。", true),
        ("手元のリストは長いので、分けないでください。", true),
        ("候補者リストは一つなので、分けないでください。", true),
        (
            "山田さんが書く資料は読みやすいので、分けないでください。",
            true,
        ),
        ("先方が使う資料は重いので、分けないでください。", true),
        ("私が選ぶ画像は横長なので、分けないでください。", true),
        ("利用者が見る図は大きいので、分けないでください。", true),
        ("担当者が作成中の表は一枚なので、分けないでください。", true),
        (
            "同僚が送信した資料も使い回すので、分けないでください。",
            true,
        ),
        (
            "私が以前作った資料は見やすいので、分けないでください。",
            true,
        ),
        ("先方が選んだ画像は見づらいので、分けないでください。", true),
        ("アナリストの資料は長いので、分けないでください。", true),
        ("お客様のリンクは一つなので、分けないでください。", true),
        ("資料も見づらいので、分けないでください。", true),
        ("チェックリストは見やすいので、分けないでください。", true),
        (
            "先方がまとめた新しいリストは必要なので、分けないでください。",
            true,
        ),
        ("先方がこの資料も読むので、分けないでください。", false),
        ("担当者がその表も読むので、分けないでください。", false),
        (
            "読み手が手元の資料も参照するので、分けないでください。",
            false,
        ),
        (
            "上司が別のリンクも参照するので、分けないでください。",
            false,
        ),
        ("担当者はこの資料も読むので、分けないでください。", false),
        ("担当者がその画像も必要なので、分けないでください。", false),
        (
            "お客様はその画像もダウンロードするので、分けないでください。",
            false,
        ),
        ("先方も表を読むので、分けないでください。", false),
        ("ドリンクは自由なので、分けないでください。", false),
        (
            "担当者のドレスコードは自由なので、分けないでください。",
            false,
        ),
        ("先方がファイルも読むので、分けないでください。", false),
        ("第三者も画像を見るので、分けないでください。", false),
        (
            "ファイルのエンコードは済んでいますが、分けないでください。",
            false,
        ),
        ("メンバーリストは長いので、分けないでください。", true),
        ("ファイルリストは長いので、分けないでください。", true),
        ("データリストは長いので、分けないでください。", true),
        ("ショッピングリストは長いので、分けないでください。", true),
        ("プレイリストは長いので、分けないでください。", true),
        ("バーコードは小さいので、分けないでください。", true),
        ("カラーコードは長いので、分けないでください。", true),
        ("ステータスコードは長いので、分けないでください。", true),
        ("ダイレクトリンクは一つなので、分けないでください。", true),
        ("ショートリンクですが、分けないでください。", true),
        (
            "先方が作った表は見た目が大事なので、分けないでください。",
            true,
        ),
        (
            "私が作った表は見てのとおり長いので、分けないでください。",
            true,
        ),
        ("私が送ったCSVは開くと重いので、分けないでください。", true),
        (
            "同僚が作ったCSVは開くと重いので、分けないでください。",
            true,
        ),
        (
            "山田さんが作った資料は読むと長いですが、分けないでください。",
            true,
        ),
        ("先方が作った表は使い回すので、分けないでください。", true),
        ("上司が作った表は読みにくいので、分けないでください。", true),
        (
            "山田さんが作った資料は読みやすいので、分けないでください。",
            true,
        ),
        ("私が作った表は使い回すので、分けないでください。", true),
        (
            "先方が送ったCSVは開くと重いので、分けないでください。",
            true,
        ),
        (
            "私が撮った画像は見ながら説明したいので、分けないでください。",
            true,
        ),
        ("メーリングリストは長いので、分けないでください。", true),
        ("ブラックリストですが、分けないでください。", true),
        ("ショッピングリストですが、分けないでください。", true),
        ("バーコードは一枚なので、分けないでください。", true),
        ("ショートリンクは一つなので、分けないでください。", true),
        ("ディープリンクですが、分けないでください。", true),
        ("ハイパーテキストですが、分けないでください。", true),
        (
            "上司が以前に作ったチェックリストは見やすいですが、分けないでください。",
            true,
        ),
        (
            "先方が管理する顧客リストは大きいので、分けないでください。",
            true,
        ),
        (
            "相手の画像は見ながら説明するので、分けないでください。",
            true,
        ),
        ("今日は添付の表は読むと長いので、分けないでください。", true),
        (
            "担当者が確認している資料は細かいので、分けないでください。",
            true,
        ),
        ("先方が提出済みの資料は長いので、分けないでください。", true),
        (
            "同僚が作成した二つの表は長いので、分けないでください。",
            true,
        ),
        ("表は重いので、分けないでください。", true),
        ("ハイパーリンクは短いので、分けないでください。", true),
        ("タイムシートは長いので、分けないでください。", true),
        ("作業用リストも大事なので、分けないでください。", true),
        (
            "同僚が作ったメンバーリストは使い回せるので、分けないでください。",
            true,
        ),
        ("リストは読みにくいので、分けないでください。", true),
        ("私の作った表も見やすいので、分けないでください。", true),
        ("先方は資料も必要なので、分けないでください。", false),
        ("相手は表も欲しいので、分けないでください。", false),
        ("上司は表も印刷するので、分けないでください。", false),
        ("先方は資料も比べるので、分けないでください。", false),
        (
            "読み手は画像もダウンロードするので、分けないでください。",
            false,
        ),
        ("相手は表も確かめるので、分けないでください。", false),
        ("同僚は画像ファイルも読むので、分けないでください。", false),
        ("課長が図も見るので、分けないでください。", false),
        ("ユーザーはグラフも見たいので、分けないでください。", false),
        ("先方は添付した表も読むので、分けないでください。", false),
        (
            "話し手は添付資料も説明するので、分けないでください。",
            false,
        ),
        ("担当者は資料も確認するので、分けないでください。", false),
        ("顧客はPDFも必要なので、分けないでください。", false),
        ("ミニマリストは忙しいので、分けないでください。", false),
        ("アナリストも参加するので、分けないでください。", false),
        (
            "ベテランジャーナリストも読むので、分けないでください。",
            false,
        ),
        ("コンテキストは伝えたので、分けないでください。", false),
        (
            "キャラクターエンコードは済んでいるので、分けないでください。",
            false,
        ),
        ("デコードは完了しているので、分けないでください。", false),
        ("レコードは残りますが、分けないでください。", false),
        ("シュリンクは不要ですが、分けないでください。", false),
        ("プロファイルは同じなので、分けないでください。", false),
        ("ソフトドリンクは自由なので、分けないでください。", false),
        ("先方は画像も見ているので、一つにまとめてください。", false),
        (
            "相手はこの資料もすでに読んだので、分けないでください。",
            false,
        ),
        ("先方は画像も添付しますが、分けないでください。", false),
        ("先方は資料も後で確認するので、分けないでください。", false),
        (
            "読み手が資料もじっくり見たいので、分けないでください。",
            false,
        ),
        ("先方が添付した画像は大きいので、分けないでください。", true),
        ("資料は見にくいので、分けないでください。", true),
        ("先方が貼った画像は見づらいので、分けないでください。", true),
        (
            "社内向けチェックリストは長いので、分けないでください。",
            true,
        ),
        ("エラーコードは複雑ですが、分けないでください。", true),
        ("マイリストは長いので、分けないでください。", true),
        ("サンプルテキストは短いので、分けないでください。", true),
        ("一つにまとめてもらえませんか、と私は聞きました。", false),
        (
            "一つにまとめてもらえませんか、と上司に尋ねられました。",
            true,
        ),
        (
            "一つにまとめてもらえませんか、と先方から聞かれました。",
            true,
        ),
        ("投稿は今日は特に、分けないでください。", false),
        ("ファイルは今日は、分けないでください。", true),
        ("議事録は見やすいので、分けないでください。", true),
        ("作業も一段落ですが、分けないでください。", false),
        ("仕事は一段落ですが、分けないでください。", false),
        ("アナリストは忙しいので、分けないでください。", false),
        (
            "担当アナリストも急いでいるので、分けないでください。",
            false,
        ),
        ("スペシャリストは忙しいので、分けないでください。", false),
        ("ジャーナリストも読むので、分けないでください。", false),
        ("構図は分かりますが、分けないでください。", false),
        ("指図ですが、分けないでください。", false),
        ("ドレスコードは関係ないですが、分けないでください。", false),
        ("コンテキストは共有済みですが、分けないでください。", false),
        ("コンテキストは分かるので、分けないでください。", false),
        ("コンテキストは共有済みなので、分けないでください。", false),
        ("レコードは一件なので、分けないでください。", false),
        ("レコードは残りますが、分けないでください。", false),
        ("エンコードは済んでいますが、分けないでください。", false),
        ("ドレスコードは自由ですが、分けないでください。", false),
        ("合図は送ったので、分けないでください。", false),
        ("構図は変えていないので、分けないでください。", false),
        ("仕事が一段落ですが、分けないでください。", false),
        ("シュリンクは不要ですが、分けないでください。", false),
        ("先方は資料も読むので、分けないでください。", false),
        ("相手は表も見たいので、分けないでください。", false),
        ("山田さんは表も見るので、分けないでください。", false),
        ("読み手は画像も確認するので、分けないでください。", false),
        ("上司は資料は読まないので、分けないでください。", false),
        ("チームはコードも読むので、分けないでください。", false),
        ("お客様はリンクも開くので、分けないでください。", false),
        ("今日は特に、分けないでください。", false),
        ("本日は、分けないでください。", false),
        ("明日は、分けないでください。", false),
        ("今日のところは、分けないでください。", false),
        ("事前の公表は明日なので、分けないでください。", false),
        ("スタイリストも忙しいので、分けないでください。", false),
        ("先方が資料も読むので、分けないでください。", false),
        (
            "資料を直す作業が一段落したので、分けないでください。",
            false,
        ),
        ("チェックリストですが、分けないでください。", true),
        ("リンクリストは長いので、分けないでください。", true),
        ("テキストファイルは長いので、分けないでください。", true),
        ("サンプルコードは長いので、分けないでください。", true),
        ("ソースコードは複雑なので、分けないでください。", true),
        ("この招待リンクは有効なので、分けないでください。", true),
        ("ワークシートは長いので、分けないでください。", true),
        ("棒グラフは細かいので、分けないでください。", true),
        ("円グラフは二つなので、分けないでください。", true),
        ("プログラムコードは短いので、分けないでください。", true),
        ("テストデータは大きいので、分けないでください。", true),
        ("シェアリンクですが、分けないでください。", true),
        ("タスクリストは長いので、分けないでください。", true),
        ("参考リンクは二つなので、分けないでください。", true),
        ("顧客リストは長いので、分けないでください。", true),
        ("Excelファイルは重いので、分けないでください。", true),
        ("グラフは横長なので、分けないでください。", true),
        ("データファイルは大きいので、分けないでください。", true),
        ("地図は見づらいので、分けないでください。", true),
        ("年表は長いので、分けないでください。", true),
        ("先方の資料は読みやすさのため、分けないでください。", true),
        ("今日は添付資料は重いので、分けないでください。", true),
        ("担当者が作成した表は重いので、分けないでください。", true),
        ("掲載したコードは長いので、分けないでください。", true),
        ("添付資料は明日は、分けないでください。", true),
        ("画像は本日も、分けないでください。", true),
        ("一つにまとめてもらえませんか？", false),
        ("一つにまとめていただけませんか？", false),
        ("一つにまとめてほしいのですが。", false),
        ("一つにまとめて送ってもらえますか？", false),
        ("一つにまとめてもらってもいいですか？", false),
        ("Excelファイルを一つにまとめてもらえませんか？", true),
        ("一つにまとめてもらえませんか、と同僚に聞かれました。", true),
        ("忙しいので今日は、分けないでください。", false),
        ("発表会ですが、分けないでください。", false),
        ("本日の発表ですが、分けないでください。", false),
        ("今日のドリンクは不要ですが、分けないでください。", false),
        ("ソフトドリンクは要りませんが、分けないでください。", false),
        ("「工程表」は長いので、分けないでください。", true),
        ("発表資料の図ですが、分けないでください。", true),
        ("Excelシートは大きいので、分けないでください。", true),
        ("参考文献リストは長いですが、分けないでください。", true),
        ("今日は、見積書は一つにまとめてもらえますか？", true),
        (
            "意図は分かるので、一つにまとめていただけると助かります。",
            false,
        ),
        ("ドキュメントは長いので、分けないでください。", true),
        ("チャンネルは忙しいので、一つにまとめてくれますか？", false),
        ("共有リンクを貼り忘れたので、分けないでください。", false),
        (
            "チャットの投稿は見やすさのため、分けないでください。",
            false,
        ),
        ("配布資料の投稿は、分けないでください。", false),
        ("先ほどの投稿ですが、分けないでください。", false),
        ("スレッドの返信を、分けないでください。", false),
        ("この件のメッセージは、分けないでください。", false),
        ("今回の投稿資料は大きいので、分けないでください。", true),
        ("発表のスライドは長いですが、分けないでください。", true),
        ("工程表は見やすさのため、分けないでください。", true),
        ("売上表ですが、分けないでください。", true),
        ("日程表は長いので、分けないでください。", true),
        ("価格表ですが、分けないでください。", true),
        ("画像ファイルですが、分けないでください。", true),
        ("画像ファイルは重いので、分けないでください。", true),
        ("動画ファイルですが、分けないでください。", true),
        ("PDFファイルは重いので、分けないでください。", true),
        ("Excelファイルですが、分けないでください。", true),
        ("エクセルファイルは重いので、分けないでください。", true),
        ("売上データは大きいので、分けないでください。", true),
        ("サンプルコードは長いですが、分けないでください。", true),
        ("ソースコードは長いので、分けないでください。", true),
        ("共有リンクは一つなので、分けないでください。", true),
        ("参照リンクですが、分けないでください。", true),
        ("CSVファイルは重いので、分けないでください。", true),
        ("Excelファイルは重いので、分けないでください。", true),
        ("CSVファイルですが、分けないでください。", true),
        ("会議資料は一つのファイルなので、分けないでください。", true),
        ("元データは重いので、分けないでください。", true),
        ("表データは重いので、分けないでください。", true),
        ("大きい表は見づらいので、分けないでください。", true),
        ("添付した表は大きいので、分けないでください。", true),
        ("先ほど送ったCSVは重いので、分けないでください。", true),
        ("見積書ですが、分けないでください。", true),
        ("議事録は長いので、分けないでください。", true),
        ("スクリーンショットは重いので、分けないでください。", true),
        ("操作手順図は一枚なので、分けないでください。", true),
        ("配布用の表ですが、分けないでください。", true),
        ("PDFの図はカラーなので、分けないでください。", true),
        ("コードの一覧は長いので、分けないでください。", true),
        ("発表用の比較表ですが、分けないでください。", true),
        (
            "ユーザープロファイルの画像は重いので、分けないでください。",
            true,
        ),
        ("結果発表は明日ですが、分けないでください。", false),
        ("公表はできませんが、分けないでください。", false),
        ("その意図は分かりますが、分けないでください。", false),
        ("ご意図は承知しましたので、分けないでください。", false),
        ("共同代表も忙しいので、分けないでください。", false),
        ("プロファイルは無関係なので、分けないでください。", false),
        (
            "ユーザープロファイルは関係ないので、分けないでください。",
            false,
        ),
        ("今日は、分けないでください。", false),
        ("悪いんだけど、分けないでください。", false),
        ("ごめんだけど、分けないでください。", false),
        (
            "画像ファイルを用意できず申し訳ないですが、分けないでください。",
            false,
        ),
        ("一つにまとめてもらえますか？", false),
        ("一つにまとめてもらえると助かります。", false),
        ("一つにまとめてお願いします。", false),
        ("一つにまとめてくれますか？", false),
        ("一つにまとめて送ってください。", false),
        ("一つにまとめていただけると助かります。", false),
        ("一つにまとめましょう。", false),
        ("PDFファイルは一つにまとめてください。", true),
        ("一つにまとめてもらえますか、と言われました。", true),
        ("一つにまとめて送ってください、と先方が言いました。", true),
        ("添付は今日は、分けないでください。", true),
        ("添付画像ですが、分けないでください。", true),
        ("参考資料は容量の都合で、分けないでください。", true),
        ("集計用のCSVは大きいですが、分けないでください。", true),
        ("発表者は急いでいますが、分けないでください。", false),
        ("代表者も同意していますので、分けないでください。", false),
        ("設計の意図は伝わりましたが、分けないでください。", false),
        ("図表を直す時間がないので、分けないでください。", false),
        ("表を添付しますが、リンクは分けないでください。", true),
        ("添付ファイルを使うので、投稿は分けないでください。", false),
        ("添付は今回も分けないでください。", true),
        ("CSVについては、今回も分けないでください。", true),
        ("今度も、投稿は分けないでください。", false),
        ("すみません、今回は分けないでください。", false),
        ("すみませんが、添付は今回も分けないでください。", true),
        ("分けないで、と私は伝えました。", false),
        ("分けないで、と私が言われました。", true),
        ("分けないで、と同僚に頼まれました。", true),
        ("分けないで、と同僚に頼みました。", false),
        ("分けないで、と山田さんが言っていました。", true),
        (
            "分けないで、と山田さんが言いましたが、やっぱり分けないでください。",
            false,
        ),
    ] {
        request["context"]["situation"] = json!(format!("{original}{tail}"));
        if finish(&request, split).is_ok() != expected {
            mismatches.push(tail);
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}

#[test]
fn scoped_answers_cannot_borrow_individual_rows_from_a_different_section() {
    let header = "| 手段 | 担当 |\n| --- | --- |";
    let original = format!(
        "## 現状\n\n{header}\n| メール | 経理 |\n| 通知 | 総務 |\n\n## 提案\n\n{header}\n| メール | 経理 |\n| 通知 | 経理 |"
    );
    let request =
        json!({"text": original, "question": "提案の通知の担当だけを表で教えてください。"});
    let mut mismatches = Vec::new();
    for (row, valid) in [
        ("| 通知 | 経理 |", true),
        ("| 通知 | 経理。 |", true),
        ("| 通知 | 経理チーム |", true),
        ("| 通知 | 総務 |", false),
        ("| 通知 | 総務。 |", false),
        ("| 通知 | 総務. |", false),
        ("| 通知 | 総務　。 |", false),
        ("| 通知 | 総務！ |", false),
        ("| 通知 | 総務! |", false),
        ("| 通知 | 経理！ |", true),
        ("| 通知 | 経理　。 |", true),
        ("| 通知 | 経理. |", true),
        ("| メール | 経理 |\n| 通知 | 総務。 |", false),
    ] {
        let output = format!("## 提案\n\n{header}\n{row}");
        if finish(&request, &output).is_ok() != valid {
            mismatches.push(row);
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
    let same_row =
        json!({"text": original, "question": "提案のメールの担当だけを表で教えてください。"});
    assert!(
        finish(
            &same_row,
            &format!("## 提案\n\n{header}\n| メール | 経理。 |")
        )
        .is_ok()
    );
}

#[test]
fn scoped_tables_keep_their_section_after_adding_periods() {
    let header = "| 手段 | 担当 |\n| --- | --- |";
    let current = format!("{header}\n| メール | 経理 |");
    let proposed = format!("{header}\n| メール | 総務 |");
    let request = json!({
        "text": format!("## 現状\n\n{current}\n\n## 提案\n\n{proposed}"),
        "question": "メールの担当を表で教えてください。"
    });
    let first = current.replace("経理", "経理。");
    let second = proposed.replace("総務", "総務。");
    assert!(
        finish(
            &request,
            &format!("## 現状\n\n{first}\n\n## 提案\n\n{second}")
        )
        .is_ok()
    );
    assert!(
        finish(
            &request,
            &format!("## 現状\n\n{second}\n\n## 提案\n\n{first}")
        )
        .is_err()
    );
    let subset = json!({
        "text": format!("## 現状\n\n{current}\n\n## 提案\n\n{current}\n| 通知 | 総務 |"),
        "question": "提案のメールの担当だけを表で教えてください。"
    });
    assert!(finish(&subset, &format!("## 提案\n\n{first}")).is_ok());
}

#[test]
fn scoped_answer_can_keep_a_subset_that_matches_an_omitted_sections_table() {
    for (header, first, second, question) in [
        (
            "| 手段 | 担当 |\n| --- | --- |",
            "| メール | 経理 |",
            "| 通知 | 総務 |",
            "提案のうち、メールの担当だけを表で教えてください。",
        ),
        (
            "| 経路 | 手順 | 備考 |\n| --- | --- | --- |",
            "| 一括 | 承認を取る | 申請<br>審査 |",
            "| 個別 | 担当に聞く | 当日 |",
            "提案の一括経路だけを表で示してください。",
        ),
    ] {
        let original =
            format!("## 現状\n\n{header}\n{first}\n\n## 提案\n\n{header}\n{first}\n{second}");
        let request = json!({"text": original, "question":question});
        let kept = format!("## 提案\n\n{header}\n{first}");
        let moved = format!("## 現状\n\n{header}\n{second}");
        let result = finish(&request, &kept).unwrap_or_else(|error| panic!("{question}: {error}"));
        assert_eq!(result["rewritten_text"], kept);
        assert!(finish(&request, &moved).is_err(), "{question}");
    }
}

#[test]
fn scoped_answer_still_detects_a_table_from_another_section_with_the_same_row_key() {
    let request = json!({
        "text": "## 現状\n\n| 手段 | 担当 |\n| --- | --- |\n| メール | 経理 |\n\n## 提案\n\n| 手段 | 担当 |\n| --- | --- |\n| メール | 総務 |\n| 通知 | 経理 |",
        "question": "提案のうち、メールの担当だけを表で教えてください。"
    });
    let kept = "## 提案\n\n| 手段 | 担当 |\n| --- | --- |\n| メール | 総務 |";
    let taken_from_other_section = kept.replace("総務", "経理");
    assert!(finish(&request, kept).is_ok());
    assert!(finish(&request, &taken_from_other_section).is_err());
}

#[test]
fn plain_tables_keep_their_sections_even_when_other_tables_have_breaks() {
    let table = "| 手段 | 担当 |\n| --- | --- |\n| メール | 経理 |";
    let second = "| 対象 | 設定 |\n| --- | --- |\n| 通知 | 無効 |";
    for preamble in [
        "",
        "| 対象 | 現状 |\n| --- | --- |\n| 通知 | 未設定<br>確認中 |\n\n",
    ] {
        let original = format!("{preamble}## 現状\n\n{table}\n\n## 提案\n\n{second}\n");
        let moved =
            format!("{preamble}## 現状\n\n確認済みです。\n\n## 提案\n\n{table}\n\n{second}\n");
        let swapped = format!("{preamble}## 現状\n\n{second}\n\n## 提案\n\n{table}\n");
        for scoped in [false, true] {
            let mut request = json!({"text": original});
            if scoped {
                request["question"] = json!("現状と提案を表で読めるようにしてください。");
            }
            assert!(finish(&request, &original).is_ok(), "scoped={scoped}");
            for text in [&moved, &swapped] {
                assert!(finish(&request, text).is_err(), "scoped={scoped}, {text}");
            }
        }
    }
}

#[test]
fn ordinary_rewrite_keeps_table_sections_when_cells_are_paraphrased() {
    for (left, revised_left, right, revised_right) in [
        (
            "| 手段 | 担当 |\n| --- | --- |\n| メール | 経理 |",
            "| 手段 | 担当 |\n| --- | --- |\n| メール | 経理。 |",
            "| 対象 | 設定 |\n| --- | --- |\n| 通知 | 無効 |",
            "| 対象 | 設定 |\n| --- | --- |\n| 通知 | 無効。 |",
        ),
        (
            "| 経路 | 担当 |\n| --- | --- |\n| 窓口 | 受付 |",
            "| 経路 | 担当 |\n| --- | --- |\n| 窓口 | 受付チーム |",
            "| 経路 | 担当 |\n| --- | --- |\n| 電話 | 総務 |",
            "| 経路 | 担当 |\n| --- | --- |\n| 電話 | 総務チーム |",
        ),
        (
            "| 手段 | 担当 |\n| --- | --- |\n| メール | 経理 |",
            "| 手段 | 担当 |\n| --- | --- |\n| メール | 経理。 |",
            "| 手段 | 担当 |\n| --- | --- |\n| メール | 総務 |",
            "| 手段 | 担当 |\n| --- | --- |\n| メール | 総務。 |",
        ),
    ] {
        let request = json!({"text":format!("## 現状\n\n{left}\n\n## 提案\n\n{right}")});
        let kept = format!("## 現状\n\n{revised_left}\n\n## 提案\n\n{revised_right}");
        let swapped = format!("## 現状\n\n{revised_right}\n\n## 提案\n\n{revised_left}");
        assert!(finish(&request, &kept).is_ok(), "{kept}");
        assert!(finish(&request, &swapped).is_err(), "{swapped}");
    }
}

#[test]
fn split_rewrite_preserves_original_table_sections_and_break_positions() {
    let original = concat!(
        "通知の再試行回数を相談したいです。\n\n",
        "## 現状\n\n| 対象 | 方法 | 備考 |\n| --- | --- | --- |\n",
        "| 通知 | 再試行なし<br>要対応 | 確認済み |\n\n",
        "## 提案\n\nB案で進めてもいいですか？"
    );
    let rewritten =
        format!("## 親投稿\n\n通知の再試行回数を相談したいです。\n\n## スレッド返信\n\n{original}");
    let moved_table = rewritten.replace(
        "## 現状\n\n| 対象 | 方法 | 備考 |\n| --- | --- | --- |\n| 通知 | 再試行なし<br>要対応 | 確認済み |\n\n## 提案",
        "## 現状\n\n現行の設定を確認しました。\n\n## 提案\n\n| 対象 | 方法 | 備考 |\n| --- | --- | --- |\n| 通知 | 再試行なし<br>要対応 | 確認済み |",
    );
    let moved_break = rewritten.replace("なし<br>要対応 | 確認済み", "なし要対応 | 確認<br>済み");
    assert_ne!(moved_table, rewritten);
    assert_ne!(moved_break, rewritten);
    for scoped in [false, true] {
        let mut request = slack_thread_request(original);
        if scoped {
            request["question"] = json!("再試行の現状と、相手に答えてほしいことは何ですか？");
        }
        assert!(finish(&request, &rewritten).is_ok(), "scoped={scoped}");
        for candidate in [&moved_table, &moved_break] {
            assert!(
                finish(&request, candidate).is_err(),
                "scoped={scoped}, {candidate}"
            );
        }
    }
}

#[test]
fn split_rewrite_still_treats_original_post_headings_as_sections() {
    let table = "| 対象 | 現状 |\n| --- | --- |\n| 通知 | 再試行なし<br>要対応 |";
    let post = "## 親投稿\n\n通知について相談です。\n\n";
    let reply = "## スレッド返信\n\nB案で進めてもいいですか？";
    let original = format!("{post}{table}\n\n{reply}");
    let moved = format!("{post}{reply}\n\n{table}");
    for scoped in [false, true] {
        let mut request = slack_thread_request(&original);
        if scoped {
            request["question"] = json!("再試行の現状を教えてください。");
        }
        assert!(finish(&request, &original).is_ok());
        assert!(finish(&request, &moved).is_err());
    }
}

#[test]
fn split_rewrite_distinguishes_a_new_wrapper_from_an_existing_same_name_heading() {
    let parent = "## 親投稿\n\n通知について相談です。\n\n";
    let reply = "## スレッド返信\n\n";
    let table = "| 対象 | 現状 |\n| --- | --- |\n| 通知 | 再試行なし<br>要対応 |";
    let original = format!("{table}\n\n{reply}B案で進めてもいいですか？");
    let wrapped = format!("{parent}{reply}{original}");
    let lost_heading = format!("{parent}{reply}{table}\n\nB案で進めてもいいですか？");
    for scoped in [false, true] {
        let mut request = slack_thread_request(&original);
        if scoped {
            request["question"] = json!("通知の現状と、着手する案を教えてください。");
        }
        assert!(finish(&request, &wrapped).is_ok(), "scoped={scoped}");
        assert!(finish(&request, &lost_heading).is_err(), "scoped={scoped}");
    }
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn slack_thread_preserves_an_existing_comparison_heading_in_the_reply() {
    let result = run(&slack_thread_request(ORIGINAL_WITH_HEADING)).unwrap();
    let text = result["rewritten_text"].as_str().unwrap();
    let (parent, reply) = text.split_once("\n## スレッド返信\n").expect(text);
    assert!(parent.starts_with("## 親投稿\n"), "{text}");
    assert!(!parent.contains("## 比較"), "{text}");
    assert!(reply.contains("\n\n## 比較\n\n- "), "{reply}");
    eprintln!("{text}");
}

const EXAMPLE_OPTIONS: &str = concat!(
    "- A案はメールにCSVを添付します。すぐに始められますが、更新のたびに手動で送ります。\n",
    "- B案は共有フォルダーにCSVを置きます。各自で見られますが、閲覧権限の管理が必要です。\n",
    "- C案はダッシュボードで公開します。期間を絞り込めますが、開発に2週間かかります。",
);
const EXAMPLE_DECISION: &str =
    "来週から使いたいので、僕はB案がよいと思います。\nB案で進めてもいいですか？";

#[test]
fn comparison_checks_require_the_email_attachment_and_dashboard_publication() {
    let mut mismatches = Vec::new();
    for (original, method, expected) in [
        (
            "メールにCSVを添付します",
            "メールにCSVを添付しません",
            Err("A案"),
        ),
        ("メールにCSVを添付します", "CSVをメールに添付します", Ok(())),
        (
            "メールにCSVを添付します",
            "メールにCSVを添付して送ります",
            Ok(()),
        ),
        ("メールにCSVを添付します", "メールを使います", Err("A案")),
        (
            "メールにCSVを添付します",
            "メールにCSVを添付して共有します",
            Ok(()),
        ),
        (
            "メールにCSVを添付します",
            "メールにCSVを添付します。ただ、やはりメールにはCSVを添付しません",
            Err("A案"),
        ),
        (
            "メールにCSVを添付します",
            "メールにCSVを添付する、という方法は使いません",
            Err("A案"),
        ),
        (
            "メールにCSVを添付します",
            "メールにCSVを添付しません。同僚は「メールにCSVを添付します。」と提案しました",
            Err("A案"),
        ),
        (
            "メールにCSVを添付します",
            "メールにCSVを添付しません。やはりメールにCSVを添付します",
            Ok(()),
        ),
        (
            "ダッシュボードで公開します",
            "ダッシュボードで公開しません",
            Err("C案"),
        ),
        (
            "ダッシュボードで公開します",
            "ダッシュボード上で公開します",
            Ok(()),
        ),
        (
            "ダッシュボードで公開します",
            "ダッシュボードを使います",
            Err("C案"),
        ),
        (
            "ダッシュボードで公開します",
            "ダッシュボードに集計結果を載せます",
            Ok(()),
        ),
        (
            "ダッシュボードで公開します",
            "ダッシュボードで公開します。ただ、今回の結果はダッシュボードで公開しません",
            Err("C案"),
        ),
        (
            "ダッシュボードで公開します",
            "ダッシュボードで公開する、という方法は使いません",
            Err("C案"),
        ),
        (
            "ダッシュボードで公開します",
            "ダッシュボードで公開しません。同僚は「ダッシュボードで公開します。」と提案しました",
            Err("C案"),
        ),
        (
            "ダッシュボードで公開します",
            "ダッシュボードでは公開しません。やはりダッシュボードに集計結果を載せます",
            Ok(()),
        ),
    ] {
        assert!(EXAMPLE_OPTIONS.contains(original));
        let actual = check_comparison(&EXAMPLE_OPTIONS.replace(original, method), EXAMPLE_DECISION);
        if actual != expected {
            mismatches.push(format!("{method}: {actual:?} != {expected:?}"));
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn comparison_checks_the_writers_sharing_decision_when_speakers_or_targets_change() {
    let mut mismatches = Vec::new();
    for (method, positive, negative, omitted) in [
        (
            "A案",
            "メールにCSVを添付します",
            "メールにCSVを添付しません",
            "添付しません",
        ),
        (
            "C案",
            "ダッシュボードで公開します",
            "ダッシュボードで公開しません",
            "公開しません",
        ),
    ] {
        for (statement, expected) in [
            (format!("{negative}。同僚は{positive}"), Err(method)),
            (format!("{positive}。同僚は{negative}"), Ok(())),
            (format!("{positive}。ただ、やはり{omitted}"), Err(method)),
            (format!("{positive}。上司は\n{omitted}"), Ok(())),
            (
                format!("{positive}。上司は{negative}。私が改めて{omitted}"),
                Err(method),
            ),
            (format!("{positive}。\n\nただ、やはり{omitted}"), Ok(())),
            (
                format!("{negative}。先輩は{positive}。私は{positive}"),
                Ok(()),
            ),
        ] {
            let comparison = EXAMPLE_OPTIONS.replace(positive, &statement);
            let actual = check_comparison(&comparison, EXAMPLE_DECISION);
            if actual != expected {
                mismatches.push(format!("{statement}: {actual:?} != {expected:?}"));
            }
        }
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn comparison_checks_preserve_claims_duration_and_approval_scope() {
    let mut failures = Vec::new();
    for (source, changed, expected) in [
        (
            "すぐに始められますが",
            "すぐに始められる、というわけではなく",
            Err("A案の長所"),
        ),
        (
            "各自で見られますが",
            "各自で見られる、というわけではなく",
            Err("B案の長所"),
        ),
        (
            "期間を絞り込めますが",
            "期間を絞り込める、というわけではなく",
            Err("C案の長所"),
        ),
        ("2週間かかります", "12週間かかります", Err("C案の短所")),
        ("2週間かかります", "１２週間かかります", Err("C案の短所")),
        ("2週間かかります", "十二週間かかります", Err("C案の短所")),
        ("2週間かかります", "二週間必要です", Ok(())),
    ] {
        assert!(EXAMPLE_OPTIONS.contains(source));
        let actual = check_comparison(&EXAMPLE_OPTIONS.replace(source, changed), EXAMPLE_DECISION);
        if actual != expected {
            failures.push(format!("{changed}: {actual:?} != {expected:?}"));
        }
    }
    let recommendation = EXAMPLE_DECISION.split_once('\n').unwrap().0;
    for (closing, expected) in [
        ("A案とB案で進めてもいいですか？", Err("B案で進めてよいか")),
        (
            "A案、それともB案で進めてもいいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "やはりC案にします。B案で進めてもいいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "やはりB案は見送ります。B案で進めてもいいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "改稿用に不足している情報を教えてください。B案で進めてもいいですか？",
            Err("改稿前の確認"),
        ),
        ("同僚はC案にします。僕はB案で進めてもいいですか？", Ok(())),
    ] {
        let decision = format!("{recommendation}\n{closing}");
        let actual = check_comparison(EXAMPLE_OPTIONS, &decision);
        if actual != expected {
            failures.push(format!("{closing}: {actual:?} != {expected:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn comparison_checks_reject_inversions_and_an_unspecific_decision() {
    assert_eq!(check_comparison(EXAMPLE_OPTIONS, EXAMPLE_DECISION), Ok(()));
    for (before, after, expected) in [
        ("各自で見られますが", "各自で見られず", "B案の長所"),
        (
            "各自で見られますが",
            "各自で見られるわけではありませんが",
            "B案の長所",
        ),
        ("すぐに始められます", "すぐには始められません", "A案の長所"),
        ("手動で送ります", "手動で送る必要はありません", "A案の短所"),
        ("管理が必要です", "管理は不要です", "B案の短所"),
        ("CSVを置きます", "CSVを置きません", "B案"),
        ("期間を絞り込めますが", "期間を絞り込めず", "C案の長所"),
        ("2週間かかります", "2週間もかかりません", "C案の短所"),
    ] {
        assert!(EXAMPLE_OPTIONS.contains(before), "{before}");
        assert_eq!(
            check_comparison(&EXAMPLE_OPTIONS.replace(before, after), EXAMPLE_DECISION),
            Err(expected)
        );
    }
    for (decision, expected) in [
        (
            "B案を来週から使います。何かありますか？",
            "B案を選びたい理由",
        ),
        (
            "来週から使いたいです。僕はB案がよいと思います。B案で進めてもいいですか？",
            "B案を選びたい理由",
        ),
        (
            "僕はB案がよいと思います。来週から使いたいので、先にA案も試します。B案で進めてもいいですか？",
            "B案を選びたい理由",
        ),
        (
            "来週から使いたいので、B案がよいとは思いません。B案で進めてもいいですか？",
            "B案を選びたい理由",
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。何かありますか？",
            "B案で進めてよいか",
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案について質問はありますか？",
            "B案で進めてよいか",
        ),
        (
            "来週から使いたいので、僕はB案を勧めます。B案で進めたいのですが、何かありますか？",
            "B案で進めてよいか",
        ),
    ] {
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, decision),
            Err(expected),
            "{decision}"
        );
    }
}

#[test]
fn comparison_checks_the_shared_csv_method_in_both_orders() {
    let original = "共有フォルダーにCSVを置きます";
    assert!(EXAMPLE_OPTIONS.contains(original));
    let mut mismatches = Vec::new();
    for (method, expected) in [
        ("共有フォルダーにはCSVを置きません", Err("B案")),
        ("共有フォルダーにはCSVを置きます", Ok(())),
        ("CSVを共有フォルダーに置きません", Err("B案")),
        ("CSVを共有フォルダーに置きます", Ok(())),
        ("CSVを共有フォルダーに置かない", Err("B案")),
        ("共有フォルダーにはCSVを置かない", Err("B案")),
        ("共有フォルダーには、CSVを置かない", Err("B案")),
        ("共有フォルダーには、CSVを置きません", Err("B案")),
        ("共有フォルダーには、CSVを置きます", Ok(())),
        ("CSVを共有フォルダーに、置かない", Err("B案")),
        ("CSVを共有フォルダーに、置きません", Err("B案")),
        ("CSVを共有フォルダーに、置きます", Ok(())),
        ("共有フォルダーにCSVを置かないようにします", Err("B案")),
        ("共有フォルダーにCSVを置くようにします", Ok(())),
        ("共有フォルダーを使います", Err("B案")),
        ("共有フォルダーにファイルを置きます", Err("B案")),
        ("共有フォルダーを使い、CSVの内容を確認します", Err("B案")),
        (
            "共有フォルダーにCSVを置きます。共有フォルダーにCSVを置かないようにします",
            Err("B案"),
        ),
        ("CSVを共有フォルダーに置く", Ok(())),
        (
            "共有フォルダーにCSVを置きます。共有フォルダーにCSVを置きたくありません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。共有フォルダーにCSVを置く予定はありません",
            Err("B案"),
        ),
        ("共有フォルダーにCSVを置く予定はありません", Err("B案")),
        ("CSVは共有フォルダーに置きます", Ok(())),
        ("CSVは共有フォルダーに置きません", Err("B案")),
        ("共有フォルダーへCSVを置きます", Ok(())),
        ("共有フォルダーにCSVを置く方針です", Ok(())),
        (
            "共有フォルダーにCSVを置かない予定です。CSVは共有フォルダーに置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。置く予定はありません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。メール添付はしません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。\n\n置く予定はありません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。同僚は「共有フォルダーにCSVを置きます。」と提案しました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。やはり共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。やはり置きません",
            Err("B案"),
        ),
        ("共有フォルダーにCSVを置きます。\r\n置きません", Err("B案")),
        ("共有フォルダーにCSVを置きます。\r\n\r\n置きません", Ok(())),
        (
            "CSVは共有フォルダーへ置く方針です。CSVは共有フォルダーへ置く予定はありません",
            Err("B案"),
        ),
        (
            "CSVは共有フォルダーへ置く予定はありません。CSVは共有フォルダーへ置く方針です",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。\n> 共有フォルダーにCSVを置きます。",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は「共有フォルダーにCSVを置きません。」と提案しました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は『共有フォルダーにCSVを置きます』と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。『共有フォルダーにCSVを置きます』と僕が決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。\n\n> 共有フォルダーにCSVを置きません。\n\n僕は共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\n\r\nやはり置きません",
            Ok(()),
        ),
        (
            "同僚は「共有フォルダーにCSVを置きます」と提案しました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。同僚は共有フォルダーにCSVを置きます",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。「共有フォルダーにCSVを置きます」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。「共有フォルダーにCSVを置きます」と僕が決めました。",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。「共有フォルダーにCSVを置きます」と同僚が決めました。",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」と決めました。",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」と決めました\r\n僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」と決めました\r\n置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。最終的に置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。やはり、置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\n\r\nやはり、置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\n> 共有フォルダーにCSVを置きません。\r\n",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。同僚は\n共有フォルダーにCSVを置きます",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「共有フォルダーにCSVを置きます」と決めました\r\n\r\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「共有フォルダーにCSVを置きます」と決めました\n\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「共有フォルダーにCSVを置きます」と決めました。\r\n\r\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「共有フォルダーにCSVを置きます」と決めました\r\n置きません",
            Err("B案"),
        ),
        (
            "僕は共有フォルダーにCSVを置きません。同僚の案では、共有フォルダーにCSVを置きます",
            Err("B案"),
        ),
        (
            "僕は共有フォルダーにCSVを置きません。同僚は「共有フォルダーにCSVを置きます。」と提案しました",
            Err("B案"),
        ),
        (
            "僕は共有フォルダーにCSVを置きません。やはり僕は共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        ("共有フォルダーにCSVを置きます。僕は置きません", Err("B案")),
        (
            "共有フォルダーにCSVを置きます。同僚は共有フォルダーにCSVを置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。同僚は、共有フォルダーにCSVを置きませんが、僕は共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\n\r\n僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\n\r\n僕は共有フォルダーにCSVを置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は最終的に、置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。\n> 共有フォルダーにCSVを置きます。\n\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「共有フォルダーにCSVを置きます」と決めました \r\n \t\r\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし、置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ、置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし、僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ、僕は「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし、\r\n「共有フォルダーにCSVを置きません」\r\nと僕が決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし置きません",
            Err("B案"),
        ),
        ("共有フォルダーにCSVを置きます。ただ置きません", Err("B案")),
        (
            "共有フォルダーにCSVを置きます。\r\n\r\nただ、CSVは共有フォルダーに置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。ただ、僕は共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ、同僚は共有フォルダーにCSVを置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし、同僚は「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ、置きませんか？",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし、やはり置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。ただ、僕は「共有フォルダーにCSVを置きます」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ同僚は「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ、僕は「CSVをローカルフォルダーに置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ、僕は「共有フォルダーにPDFを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし、\n「共有フォルダーにCSVを置きません」\nと僕が決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし、僕は「共有フォルダーにCSVを置きません」\n\nと決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ同僚は\r\n「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし、僕は\r\n\r\n「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし僕は\r\n「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ、\n僕は\n「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\nしかし、\r\n置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。\n\nしかし、置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\n\r\nただ、置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ、同僚は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\nしかし、\r\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。共有フォルダーにCSVを置きませんが、別の方法で共有します",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。共有フォルダーにCSVを置きません。別の方法で共有します",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」\nと決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」\r\nと決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」\n\nと決めました",
            Err("B案"),
        ),
        ("まずは、共有フォルダーにCSVを置きます", Ok(())),
        ("最終的に共有フォルダーにCSVを置きます", Ok(())),
        (
            "共有フォルダーにCSVを置きません。同僚は\r\nまずは資料を確認し、\r\n共有フォルダーにCSVを置きます",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。同僚は\r\nまずは資料を確認し、\r\n僕は共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「共有フォルダーにCSVを置きます」と決めました\n\n僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「共有フォルダーにCSVを置きます」と決めました\r\n\r\n僕は共有フォルダーにCSVを置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」\r\n \t\r\nと決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。「共有フォルダーにCSVを置きます」\nと同僚が決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は「共有フォルダーにCSVを置きます」\nと決めました\r\n僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。同僚は\nまずは資料を確認し、\n共有フォルダーにCSVを置きます",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。同僚は\r\n資料を確認しました。\r\nまずは、共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きません。同僚は\r\nまずは資料を確認し、\r\nまずは、僕は共有フォルダーにCSVを置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただ、僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。CSVはローカルフォルダーに置く予定です。ただ、僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただ、僕は共有フォルダーにPDFを置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。CSVは共有フォルダーに置く予定です。ただ、僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。\r\n\r\nただ、僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\nただ、僕は「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\nただ、僕は共有フォルダーにCSVを置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認しました。\r\nただ、僕は「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\nただ、同僚は「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\n\r\nただ、僕は「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。\r\n\r\nただ、僕は「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。\nただ、\n「共有フォルダーにCSVを置きません」\nと同僚が決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただ僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。CSVはローカルフォルダーに置く予定です。ただ僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただ、僕は「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただ僕は共有フォルダーにPDFを置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ローカルフォルダーにCSVを置く予定です。ただ僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。改めて共有フォルダーにCSVを置きます。ただ、僕は「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚はPDFを共有フォルダーに置く予定です。ただ僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\nただ、「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\nただ、僕は\r\n「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\nただ、僕は\r\n\r\n「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。同僚は\r\n資料を確認し、\r\nただ、僕は「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。月報を共有フォルダーへ置く方針です。ただ僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は共有フォルダーに置く予定です。ただ僕は置きません",
            Err("B案"),
        ),
    ] {
        let actual = check_comparison(&EXAMPLE_OPTIONS.replace(original, method), EXAMPLE_DECISION);
        if actual != expected {
            mismatches.push(format!(
                "{method}\n  actual {actual:?}, expected {expected:?}"
            ));
        }
    }
    let original_statement =
        "共有フォルダーにCSVを置きます。各自で見られますが、閲覧権限の管理が必要です。";
    assert!(EXAMPLE_OPTIONS.contains(original_statement));
    for (statement, expected) in [
        (
            "共有フォルダーにCSVを置かず、各自で見られますが、閲覧権限の管理が必要です。",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置き、各自で見られますが、閲覧権限の管理が必要です。",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置かずに、各自で見られますが、閲覧権限の管理が必要です。",
            Err("B案"),
        ),
        (
            "CSVを共有フォルダーに、置かず、各自で見られますが、閲覧権限の管理が必要です。",
            Err("B案"),
        ),
        (
            "CSVを共有フォルダーに、置き、各自で見られますが、閲覧権限の管理が必要です。",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置いて、各自で見られますが、閲覧権限の管理が必要です。",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置かずに\n各自で見られますが、閲覧権限の管理が必要です。",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置かずに\r\n各自で見られますが、閲覧権限の管理が必要です。",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置かずに、\r\n各自で見られますが、閲覧権限の管理が必要です。",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置かない\r\n各自で見られますが、閲覧権限の管理が必要です。",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置いて\r\n各自で見られますが、閲覧権限の管理が必要です。",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置かない\n各自で見られますが、閲覧権限の管理が必要です。",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きますが、閲覧権限の管理が必要です。各自で見られます。",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。閲覧権限の管理が必要です。各自で見られます。",
            Ok(()),
        ),
    ] {
        let actual = check_comparison(
            &EXAMPLE_OPTIONS.replace(original_statement, statement),
            EXAMPLE_DECISION,
        );
        if actual != expected {
            mismatches.push(format!(
                "{statement}\n  actual {actual:?}, expected {expected:?}"
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn comparison_checks_contrastive_conjunctions_at_placement_boundaries() {
    let original = "共有フォルダーにCSVを置きます";
    let mut mismatches = Vec::new();
    for (method, expected) in [
        (
            "共有フォルダーにCSVを置きます。ただ僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。ただ僕は「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただ僕は「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。しかし僕は「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。しかし僕は「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただし僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。ただし僕は「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただし僕は「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。しかしながら僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。しかしながら僕は「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。しかしながら僕は「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただし置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。CSVはローカルフォルダーに置く予定です。しかしながら、僕は置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\nただし、僕は「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\nしかしながら\r\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただし僕は共有フォルダーにCSVを置きます。僕は「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。しかしながらPDFは共有フォルダーに置く予定です。僕は「置きません」と決めました",
            Ok(()),
        ),
    ] {
        let actual = check_comparison(&EXAMPLE_OPTIONS.replace(original, method), EXAMPLE_DECISION);
        if actual != expected {
            mismatches.push(format!(
                "{method}\n  actual {actual:?}, expected {expected:?}"
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn comparison_checks_placement_decisions_with_immediacy_adverbs() {
    let original = "共有フォルダーにCSVを置きます";
    let mut mismatches = Vec::new();
    for (method, expected) in [
        (
            "共有フォルダーにCSVを置きます。ただちに僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。ただちに、僕は「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は直ちに共有フォルダーにCSVを置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。すぐに私が「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は「ただちに置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。ただし、ただちに僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただちに僕は「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。CSVはローカルフォルダーに置く予定です。僕はただちに置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただちに同僚は「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\nただちに\r\n置きません",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。ただちに僕は\r\n\r\n「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。PDFは共有フォルダーに置く予定です。ただちに僕は共有フォルダーにCSVを置きます。僕は置きません",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きません。僕は直ちにCSVを共有フォルダーに置きます",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\nただちに僕は「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\r\n資料を確認し、\r\n僕は\r\nただちに「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\n資料を確認し、\n僕は\n直ちに、\nすぐに「置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\n資料を確認し、\n僕は\n今すぐ「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は\r\nやはり「共有フォルダーにCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は\nただちに「共有フォルダーに\nCSVを置きません」と決めました",
            Err("B案"),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\n今すぐ「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\n資料を確認し、\n僕は\nただちに\n\n「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\n資料を確認し、\n僕は\n\nただちに「置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。同僚は\n直ちに「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
        (
            "共有フォルダーにCSVを置きます。僕は\n資料を確認し、\n同僚は\nただちに「共有フォルダーにCSVを置きません」と決めました",
            Ok(()),
        ),
    ] {
        let actual = check_comparison(&EXAMPLE_OPTIONS.replace(original, method), EXAMPLE_DECISION);
        if actual != expected {
            mismatches.push(format!(
                "{method}\n  actual {actual:?}, expected {expected:?}"
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn contrastive_conjunction_does_not_split_words() {
    let words = ["ただちに", "ただし書き"];
    let (_, _, speaker) = writer_patterns();
    assert_eq!(
        words.map(|text| strip_contrastive_conjunction(text, |_, rest| speaker.is_match(rest))),
        words
    );
}

#[test]
fn comparison_checks_reject_a_requirement_negated_after_a_comma() {
    let options = EXAMPLE_OPTIONS.replace(
        "閲覧権限の管理が必要です。",
        "閲覧権限の管理が必要、というわけではありません。",
    );
    assert_eq!(
        check_comparison(&options, EXAMPLE_DECISION),
        Err("B案の短所")
    );
}

#[test]
fn comparison_checks_accept_rephrased_permission_requirement() {
    let options = EXAMPLE_OPTIONS.replace(
        "閲覧権限の管理が必要です。",
        "閲覧権限を管理する必要があります。",
    );
    assert_eq!(check_comparison(&options, EXAMPLE_DECISION), Ok(()));
}

#[test]
fn comparison_checks_distinguish_approval_from_availability() {
    for question in [
        "B案で都合のいい曜日はいつですか？",
        "B案では何曜日がいいですか？",
    ] {
        let decision = EXAMPLE_DECISION.replace("B案で進めてもいいですか？", question);
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &decision),
            Err("B案で進めてよいか"),
            "{question}"
        );
    }
}

#[test]
fn comparison_checks_accept_approval_after_stating_the_plan() {
    let decision = EXAMPLE_DECISION.replace(
        "B案で進めてもいいですか？",
        "B案で進めようと思いますが、よろしいでしょうか？",
    );
    assert_eq!(check_comparison(EXAMPLE_OPTIONS, &decision), Ok(()));
}

#[test]
fn comparison_checks_resolve_this_plan_after_a_switch() {
    for (question, expected) in [
        (
            "今回はB案からA案に切り替え、この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "今回はA案からB案に切り替え、この案で進めてよいですか？",
            Ok(()),
        ),
    ] {
        let decision = EXAMPLE_DECISION.replace("B案で進めてもいいですか？", question);
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &decision),
            expected,
            "{question}"
        );
    }
}

#[test]
fn comparison_checks_keep_the_plan_when_a_switch_is_declined() {
    for closing in [
        "B案のまま進めます。A案への切替は見送ります。この案で進めてよいですか？",
        "共有フォルダーからメール添付に切り替える案は見送ります。この案で進めてよいですか？",
    ] {
        let decision = EXAMPLE_DECISION.replace("B案で進めてもいいですか？", closing);
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &decision),
            Ok(()),
            "{closing}"
        );
    }
}

#[test]
fn comparison_checks_resolve_switches_named_by_their_methods() {
    for (closing, expected) in [
        (
            "共有フォルダーからメール添付に切り替え、この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "共有フォルダーからメール添付に切り替えます。ダッシュボードへの切替は見送ります。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "メール添付から共有フォルダーに切り替え、この案で進めてよいですか？",
            Ok(()),
        ),
    ] {
        let decision = EXAMPLE_DECISION.replace("B案で進めてもいいですか？", closing);
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &decision),
            expected,
            "{closing}"
        );
    }
}

#[test]
fn comparison_checks_reject_switching_to_a_different_plan_before_approval() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    let closings = [
        "A案に切り替えて進めます。この案で進めてよいですか？",
        "A案に切り替えました。この案で進めてよいですか？",
        "ダッシュボードに切り替えて進めます。この案で進めてよいですか？",
        "A案に変更しました。補足は明日送ります。この案で進めてよいですか？",
        "A案にします。この案で進めてよいですか？",
    ];
    let results = closings
        .map(|closing| check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")));
    assert_eq!(results, [Err("B案で進めてよいか"); 5], "{closings:?}");
    assert_eq!(
        closings.map(approval_target),
        [
            Some(SharingMethod::EmailAttachment),
            Some(SharingMethod::EmailAttachment),
            Some(SharingMethod::Dashboard),
            Some(SharingMethod::EmailAttachment),
            Some(SharingMethod::EmailAttachment),
        ],
        "{closings:?}"
    );
}

#[test]
fn comparison_checks_accept_an_explicit_switch_to_the_shared_folder() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    for closing in [
        "共有フォルダーに切り替えて進めます。この案で進めてよいですか？",
        "B案に切り替えました。この案で進めてよいですか？",
        "A案に切り替えました。共有フォルダーに変更しました。補足は明日送ります。この案で進めてよいですか？",
        "A案に変更しました。B案にします。補足は明日送ります。この案で進めてよいですか？",
    ] {
        assert_eq!(
            approval_target(closing),
            Some(SharingMethod::SharedFolder),
            "{closing}"
        );
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
            Ok(()),
            "{closing}"
        );
    }
}

#[test]
fn comparison_checks_reject_an_unresolved_approval_reference() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    for closing in [
        "A案かB案かはまだ決めていません。この案で進めてよいですか？",
        "まだ決めていません。補足は明日送ります。この案で進めてよいですか？",
        "どの案にするかは、まだ決めていません。共有フォルダーなら、各自で確認できます。この案で進めてよいですか？",
        "A案かB案にします。補足は明日送ります。この案で進めてよいですか？",
        "A案またはB案にします。この案で進めてよいですか？",
        "A案にしますか？補足は明日送ります。この案で進めてよいですか？",
        "A案かB案で進めてよいですか？",
    ] {
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
            Err("B案で進めてよいか"),
            "{closing}"
        );
        assert_eq!(approval_target(closing), None, "{closing}");
    }
}

#[test]
fn comparison_checks_keep_the_selection_across_a_note_about_access() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    for (selection, target, result) in [
        (
            "B案のまま進めます。",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案に切り替えました。",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案かB案かはまだ決めていません。",
            None,
            Err("B案で進めてよいか"),
        ),
    ] {
        for note in [
            "共有フォルダーなら各自で確認できます。",
            "共有フォルダーなら、各自で確認できます。",
        ] {
            let closing = format!("{selection}{note}この案で進めてよいですか？");
            assert_eq!(approval_target(&closing), target, "{closing}");
            assert_eq!(
                check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
                result,
                "{closing}"
            );
        }
    }
}

#[test]
fn comparison_checks_reject_conflicting_approval_across_a_note() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    for closing in [
        "A案に切り替えます。B案で進めてよいですか？",
        "A案に切り替えます。詳細は別途送ります。B案で進めてよいですか？",
        "A案に切り替えます。補足は明日送ります。B案で進めてよいですか？",
        "A案に切り替えます。詳細はまだ決めていません。B案で進めてよいですか？",
        "A案に切り替えます。補足の送付日を変更しました。B案で進めてよいですか？",
    ] {
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
            Err("B案で進めてよいか"),
            "{closing}"
        );
    }
    assert_eq!(
        approval_target("A案に切り替えます。詳細は別途送ります。この案で進めてよいですか？"),
        Some(SharingMethod::EmailAttachment)
    );
    assert_eq!(
        check_comparison(
            EXAMPLE_OPTIONS,
            &format!(
                "{recommendation}\nB案のまま進めます。詳細は別途送ります。B案で進めてよいですか？"
            )
        ),
        Ok(())
    );
}

#[test]
fn comparison_checks_distinguish_a_quoted_question_from_a_plan_change() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    for (closing, target, result) in [
        (
            "B案のまま進めます。補足ですが、「A案に変更しますか？」と聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案のまま進めます。連絡には『先方に「A案にしますか？」と聞かれました。』とありました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "「A案に変更しますか？」と聞かれたので、A案に変更します。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案に変更します。補足ですが、「B案にしますか？」と聞かれました。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
    ] {
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
            result,
            "{closing}"
        );
        assert_eq!(approval_target(closing), target, "{closing}");
    }
}

#[test]
fn comparison_checks_use_the_speaker_of_a_quoted_decision() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    for (closing, target, result) in [
        (
            "今回は『A案に変更します』と決めました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「A案を採用します」と決めました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "私は「A案に変更します。」と決めました。先方から「B案に変更しますか？」と聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案に変更しました。『B案にします』と私が決めました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案のまま進めます。先方は『私はA案に変更します』と決めました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案のまま進めます。「私はA案に変更します」と先方が決めました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
    ] {
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
            result,
            "{closing}"
        );
        assert_eq!(approval_target(closing), target, "{closing}");
    }
}

#[test]
fn comparison_checks_distinguish_a_quoted_decline_from_an_undecided_choice() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    let cases = [
        (
            "B案のまま進めます。私は「A案に変更しません」と決めました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案で進めます。私は「B案に変更しません」と決めました。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案で進めます。私は「B案に変更しません」と決めました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "B案のまま進めます。私は「A案に変更しません」と決めました。どの案にするかは、まだ決めていません。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案のまま進めます。僕は「A案を採用しません」と決めました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案で進めます。僕は「B案を採用しません」と決めました。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案で進めます。僕は「B案にしません」と決めました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "B案のまま進めます。僕は「B案を採用しません」と決めました。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
    ];
    let results = cases.each_ref().map(|(closing, _, _)| {
        check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}"))
    });
    assert_eq!(
        results,
        cases.each_ref().map(|(_, _, expected)| *expected),
        "{cases:?}"
    );
    for (closing, target, _) in cases {
        assert_eq!(approval_target(closing), target, "{closing}");
    }
}

#[test]
fn comparison_checks_require_a_new_choice_after_withdrawal() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    for (closing, target, result) in [
        (
            "僕は「B案を採用しません」と決めました。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「B案を採用しません」と決めました。補足は明日送ります。A案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「B案を採用しません」と決めました。B案にしますか？B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「B案を採用しません」と決めました。A案にします。A案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。僕は「A案を採用しません」と決めました。B案にします。B案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
    ] {
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
            result,
            "{closing}"
        );
        assert_eq!(approval_target(closing), target, "{closing}");
    }
}

#[test]
fn comparison_checks_allow_explicit_reselection_after_withdrawal() {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    let withdrawn = "僕は「B案を採用しません」と決めました。";
    let questions = [
        "B案で進めてよいですか？",
        "この案で進めてよいですか？",
        "共有フォルダーで進めてよいですか？",
    ];
    for question in questions {
        let closing = format!("{withdrawn}{question}");
        assert_eq!(approval_target(&closing), None, "{closing}");
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
            Err("B案で進めてよいか"),
            "{closing}"
        );
    }
    let reselected = questions.map(|question| {
        let closing = format!("{withdrawn}B案にします。{question}");
        (
            approval_target(&closing),
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
        )
    });
    assert_eq!(
        reselected,
        questions.map(|_| (Some(SharingMethod::SharedFolder), Ok(()))),
        "{questions:?}"
    );
}

#[test]
fn comparison_checks_use_the_writers_choice_after_a_decline() {
    assert_comparison_closings(&[
        (
            "B案は見送ります。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案で進めません。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案は見送ります。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は見送ります。B案を選びます。B案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案で進めません。A案を選びます。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「B案を採用しません」と決めました。同僚はB案にします。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「B案を採用しません」と決めました。僕はB案にします。B案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "僕は「B案を採用しません」と決めました。同僚は、A案からB案にします。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「B案を採用しません」と決めました。僕はB案を選びます。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "僕は「B案を採用しません」と決めました。同僚はB案を選びます。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。A案を選びます。同僚はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "B案で進めません。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "同僚はA案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "同僚はB案で進めません。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
    ]);
}

#[test]
fn comparison_checks_require_the_writers_explicit_reselection() {
    assert_comparison_closings(&[
        (
            "B案は見送ります。仮にB案に切り替え、この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。仮にB案に切り替え、B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。同僚は今回はB案にします。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。今回はB案に切り替え、この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は見送ります。僕は今回はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。仮にB案に切り替え、この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
    ]);
}

#[test]
fn comparison_checks_follow_the_writers_choices_across_clauses() {
    assert_comparison_closings(&[
        (
            "僕は「B案を採用しません」と決めました。B案にします。B案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "僕は「B案を採用しません」と決めました。B案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "僕は「B案にしません」と決めました。共有フォルダーを採用します。この案を採用してよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "僕は「B案を採用しません」と決めました。B案にしますか？B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案のまま進めます。A案への切替は見送ります。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案に変更しました。共有フォルダーなら各自で確認できます。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案またはB案にします。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "どの案にするかは、まだ決めていません。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。同僚はB案を選びました。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。僕は今回、B案を選びました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は見送ります。A案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。A案にします。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「B案を採用しません」と決めました。同僚は今回、B案を選びました。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "僕は「B案を採用しません」と決めました。同僚の田中さんはB案を選びました。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案を見送ります。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案は見送りますが、補足は明日送ります。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は見送りますが、A案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送りますが、A案にします。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "資料は届きましたか？僕は「A案を採用します」と決めました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
    ]);
}

#[test]
fn comparison_checks_follow_an_explicit_writer_after_a_clause_boundary() {
    assert_comparison_closings(&[
        (
            "B案は見送ります。同僚はA案にしますが、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は見送ります。理由は後で共有しますが、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は見送ります。僕は改めてB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "僕は最終的に、A案にします。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。仮にA案にするとしても、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は採用しません。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。同僚はA案にします。僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "僕は今回、A案にします。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
    ]);
}

#[test]
fn comparison_checks_keep_attribution_at_clause_boundaries() {
    assert_comparison_closings(&[
        (
            "B案は見送ります。同僚はA案にしますが、B案を選びます。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。仮に、僕はB案にします。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。同僚はA案にしますが、僕は「B案を採用します」と決めました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "同僚はA案にしますが、僕はB案を採用しません。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
    ]);
}

#[test]
fn comparison_checks_respect_attribution_questions_and_withdrawals() {
    assert_comparison_closings(&[
        (
            "B案は見送ります。同僚はA案にしますが、「B案を採用します」と僕が決めました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は見送ります。同僚はA案にします。「B案を採用します」と僕が決めました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか？B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にします。B案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案は選びません。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案を選びません。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。同僚は今回はB案に切り替え、この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。今回はB案に切り替え、A案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "B案は見送ります。同僚はA案にしますが、「B案を採用します」と同僚が決めました。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
    ]);
}

#[test]
fn comparison_checks_keep_the_writers_choice_after_a_reported_question() {
    assert_comparison_closings(&[
        (
            "A案にします。B案にしますか、と聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。「B案にしますか」と聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "同僚はA案にしますが、「B案は選びません」と僕が決めました。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。A案は選びませんか、と同僚に聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか、と聞かれました。B案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか、と聞かれました。A案は選びません。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にしますかと聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にしますか？と同僚に聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
    ]);
}

#[test]
fn comparison_checks_separate_a_reported_question_from_the_following_statement() {
    assert_comparison_closings(&[
        (
            "A案にします。B案にしますか？と聞かれましたので、補足を共有します。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と聞かれましたので、補足を共有します。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案にしますか？と同僚から聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか、と同僚から聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。「B案にしますか？」と同僚から聞かれましたので、補足を共有します。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか、と同僚に聞かれましたので、補足を共有します。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれましたので、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか、と同僚に聞かれたので、僕はA案を選びません。A案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "B案にしますか？この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。同僚はB案にしますか？と聞かれたので、B案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "B案にしますか？と同僚に聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案にしますか、と同僚から聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案にしますか、と同僚に聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
    ]);
}

#[test]
fn comparison_checks_distinguish_ask_reports_and_causal_follow_ups() {
    assert_comparison_closings(&[
        (
            "A案にします。B案にしますか、と尋ねられました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか、と尋ねられました。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。「B案にしますか」と尋ねられました。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれたため、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれたので、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "B案にしますか？と同僚から尋ねられました。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。「B案にしますか？」と同僚に尋ねられたため、僕はA案を選びません。A案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にしますか？この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。同僚は「B案にしますか」と尋ねられたため、B案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。「B案にしますか」と同僚から尋ねられたため、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
    ]);
}

#[test]
fn comparison_checks_keep_report_continuations_on_the_same_line() {
    assert_comparison_closings(&[
        (
            "A案にします。B案にしますか？と同僚から聞かれました　ので、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました　ので、僕はA案を選びません。A案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました ので、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました ので、僕はA案を選びません。A案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました\nので、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました。ので、僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にしますか？\r\nと同僚から聞かれました。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれましたので、\nB案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました\tので、　僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれた　 ため、 　僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
    ]);
}

#[test]
fn comparison_checks_read_the_named_writer_after_a_finished_report() {
    assert_comparison_closings(&[
        (
            "A案にします。B案にしますか？と同僚から聞かれました\n僕はB案にします。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました\r\n僕はA案を選びません。A案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました\nB案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれたため、\nB案にします。この案で進めてよいですか？",
            Some(SharingMethod::EmailAttachment),
            Err("B案で進めてよいか"),
        ),
    ]);
}

#[test]
fn comparison_checks_apply_each_named_decision_after_a_report() {
    assert_comparison_closings(&[
        (
            "A案にします。B案にしますかと聞かれた\n僕はB案にします\n僕はB案を選びません。B案でいいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますか？と同僚から聞かれました\n僕はB案にします\n僕はB案を選びません。B案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。「B案にしますか？」と聞かれました\r\n僕はB案にします\r\n僕はB案を選びません。B案でいいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますかと聞かれた\n僕はB案にします。僕はB案を選びません。B案でいいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にします。B案にしますかと聞かれた\n僕はB案にします\n同僚はB案を選びません。B案でいいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
        (
            "A案にしますか？と同僚から聞かれたため、\n僕はB案を選びません。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にしますか？と同僚から聞かれたので、\r\n僕はB案を選びません。この案で進めてよいですか？",
            None,
            Err("B案で進めてよいか"),
        ),
        (
            "A案にしますか？と同僚から聞かれたため、\nB案を選びません。この案で進めてよいですか？",
            Some(SharingMethod::SharedFolder),
            Ok(()),
        ),
    ]);
}

#[test]
fn comparison_checks_keep_a_withdrawal_when_a_colleague_quotes_the_recommendation() {
    let decision = "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は『来週から使いたいので、僕はB案がよいと思います。』と話しました。この案で進めてよいですか？";
    assert_eq!(
        check_comparison(EXAMPLE_OPTIONS, decision),
        Err("B案で進めてよいか")
    );
}

#[test]
fn comparison_checks_attribute_recommendations_to_their_speaker() {
    let mut mismatches = Vec::new();
    for (decision, expected) in [
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。\n\n> 来週から使いたいので、僕はB案を勧めます。\n\nこの案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。\n\n> 同僚からコメントが届きました。\n来週から使いたいので、僕はB案を勧めます。\n\nこの案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は『来週から使いたいので、B案がよいと思っています』と伝えました。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "僕は『来週から使いたいので、B案がよいと思っています』と伝えました。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "結論から言うと、来週から使いたいので、僕はB案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は、\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は、来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は、\r\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "僕は、\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "同僚はA案を勧めましたが、\n僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "同僚はA案を勧めましたが、\r\n僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "同僚はA案を勧めましたが、僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "同僚はA案を勧めました。\n僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "同僚はA案を勧めましたが、\n僕はB案がよいと思います。来週から使いたいからです。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "同僚はA案を勧めましたが、\n来週から使いたいので、僕はB案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚はA案を勧めましたが、\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は\r\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚は\n僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚はA案を勧めましたが、\n僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "結論は\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "結論は\r\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "結論は\n来週から使いたいので、僕はB案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "それでは\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "それでは\r\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "それでは\n\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "それでは\n僕は来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚も\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚も来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "それでは、\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "結論は、\r\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚も\r\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚も、\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚も\r\n僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "そもそも\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "そもそも\r\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "そもそも\n\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "まずは\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "まずは\r\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "まずは\n\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "まずは、\r\n来週から使いたいので、B案がよいと思います。B案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。上司は\r\n僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。上司は\r\n\r\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。上司は\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。上司は\r\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。上司は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。上司は、\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。担当者は\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚も\n\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。上司は\n僕は来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います\r\nB案で進めてもいいですか？",
            Ok(()),
        ),
        (
            "来週から使いたいので、僕はB案がよいと思います。B案は見送ります。同僚の田中さんも\n来週から使いたいので、B案を勧めます。この案で進めてよいですか？",
            Err("B案で進めてよいか"),
        ),
    ] {
        let actual = check_comparison(EXAMPLE_OPTIONS, decision);
        if actual != expected {
            mismatches.push(format!(
                "{decision}\n  actual {actual:?}, expected {expected:?}"
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

fn assert_comparison_closings(cases: &[(&str, Option<SharingMethod>, Result<(), &'static str>)]) {
    let (recommendation, _) = EXAMPLE_DECISION.split_once('\n').unwrap();
    let mut mismatches = Vec::new();
    for (closing, target, result) in cases {
        let actual = (
            approval_target(closing),
            check_comparison(EXAMPLE_OPTIONS, &format!("{recommendation}\n{closing}")),
        );
        let expected = (target.as_ref(), *result);
        if (actual.0.as_ref(), actual.1) != expected {
            mismatches.push(format!(
                "{closing}\n  actual {actual:?}, expected {expected:?}"
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn comparison_checks_reject_a_reason_attached_to_another_action() {
    for decision in [
        concat!(
            "来週から使いたいので、今週はA案で試しますが、それとは別に私はB案を推奨します。",
            "B案で進めてもいいですか？",
        ),
        "B案を推奨します。A案で試すのは、来週から使いたいからです。B案で進めてもいいですか？",
    ] {
        assert_eq!(
            check_comparison(EXAMPLE_OPTIONS, decision),
            Err("B案を選びたい理由"),
            "{decision}"
        );
    }
}

#[test]
fn comparison_checks_accept_different_wording_for_the_same_points() {
    let options = concat!(
        "- A案はCSVを添付してメールで送ります。即日開始できる一方、更新のたびに手作業で送信が必要です。\n",
        "- B案は共有フォルダにCSVを置きます。メンバーがそれぞれ確認でき、アクセス権の管理が要ります。\n",
        "- C案はダッシュボードで公開します。期間で絞れますが、開発には2週間必要です。",
    );
    for decision in [
        "B案を勧めます。来週から利用したいからです。\nこの案で進めてよいでしょうか。",
        "来週には使い始めたいです。そのためB案を提案します。B案の採用でどうでしょうか？",
        "来週から使い始めたいので、私はB案を推奨します。B案を採用してもよろしいでしょうか？",
        "来週から運用を始めたいので、今回はB案で進めたいです。B案で進めて問題ないでしょうか？",
    ] {
        assert_eq!(check_comparison(options, decision), Ok(()), "{decision}");
    }
}

// These assertions describe the facts in this fixture, not general rewrite validation.
fn check_comparison(comparison: &str, decision: &str) -> Result<(), &'static str> {
    let (_, comparison) = comparison.split_once("A案").ok_or("A案")?;
    let (a, comparison) = comparison.split_once("B案").ok_or("B案")?;
    let (b, c) = comparison.split_once("C案").ok_or("C案")?;
    let (boundaries, writer_prefix, speaker) = writer_patterns();
    // A comma before a nominalizer does not end the claim being tested.
    let continuation = Regex::new(r"、[\p{Zs}\t]*(という|こと|わけ)").unwrap();
    let [a, b, c] = [a, b, c].map(|option| continuation.replace_all(option, "$1"));
    let (a, b, c) = (a.as_ref(), b.as_ref(), c.as_ref());
    let [a_claims, b_claims, c_claims] = [a, b, c].map(|option| {
        let body = option.trim_start().trim_start_matches('*');
        let body = body.strip_prefix(['は', '：', ':']).unwrap_or(body);
        speaker_decision_text(body, &boundaries, &speaker)
    });
    // Require an affirmative predicate to end at a clause boundary.
    // A matching verb stem also occurs in negatives such as 見られず.
    let clause_end = r"(?:[。！？、]|\r?\n|$|が|一方|ものの|けれど)";
    let matches = |text: &str, pattern: &str| Regex::new(pattern).unwrap().is_match(text);
    let gap = r"[\p{Zs}\t、]*";
    let file = r"CSV(?:ファイル)?[をは]";
    let email = r"メール(?:に|で|へ)は?";
    let affirmative_suru = r"(?:します|する(?:案|方法)です|する|して|し)";
    let negative_suru = concat!(
        r"(?:し(?:ません|ない(?:ようにします)?)|せず|",
        r"する(?:(?:予定|つもり)はありません|(?:という)?(?:案|方法)[はを](?:使い|採用し)ません))",
    );
    let send = r"送(?:ります|る|って|り)";
    let send_or_share = format!(r"(?:{send}|共有{affirmative_suru})");
    let attach = format!(
        r"添付(?:(?<declined>{negative_suru})|して{gap}{send_or_share}|{affirmative_suru})"
    );
    let attachment = Regex::new(&format!(
        r"(?:(?<target>(?:{email}{gap}{file}|{file}{gap}{email}){gap})?{attach}|(?<delivery>{file}{gap}添付して{gap}メールで{gap}{send_or_share}|(?:メール添付で{gap}{file}|{file}{gap}メール添付で){gap}{send_or_share})){clause_end}"
    ))
    .unwrap();
    if !keeps_writer_method(
        &a_claims,
        &attachment,
        &boundaries,
        &writer_prefix,
        &speaker,
        captured_method_target,
    ) {
        return Err("A案");
    }
    if !keeps_shared_csv_placement(&b_claims, clause_end, &boundaries, &writer_prefix, &speaker) {
        return Err("B案");
    }
    let dashboard = format!(
        r"(?:(?:今回の)?(?:集計)?結果[はを]{gap})?ダッシュボード(?:上)?(?:で|に|へ)は?{gap}(?:(?:集計)?結果を{gap})?"
    );
    let publication = Regex::new(&format!(
        r"(?<target>{dashboard})?(?:(?<declined>(?:公開|掲載){negative_suru}|載せ(?:ません|ない))|(?:公開|掲載){affirmative_suru}|載せ(?:ます|る|て)){clause_end}"
    ))
    .unwrap();
    if !keeps_writer_method(
        &c_claims,
        &publication,
        &boundaries,
        &writer_prefix,
        &speaker,
        captured_method_target,
    ) {
        return Err("C案");
    }
    for (text, pattern, meaning) in [
        (
            a,
            r"(?:すぐ|即日)[^。\n]*(?:始められ|開始でき|利用でき)(?:る|ます)?",
            "A案の長所",
        ),
        (
            a,
            r"(?:手動|手作業|手で)[^。\n]*(?:送(?:り|り直し)ます|送る必要が(?:ある|あります)|送る手間が(?:かかる|かかります)|送信が必要(?:です)?)",
            "A案の短所",
        ),
        (
            b,
            r"(?:各自|自分で|それぞれ)[^。\n]*(?:見られ|閲覧でき|確認でき|アクセスでき)(?:る|ます)?",
            "B案の長所",
        ),
        (
            c,
            r"期間[^。\n]*(?:絞り込め|絞れ|指定でき)(?:る|ます)?",
            "C案の長所",
        ),
        (
            c,
            r"(?:^|[^\p{N}〇零一二三四五六七八九十百千万億兆])(?:2|２|二)週間[^。\n]*(?:かかる|かかります|必要(?:です)?|要します|要る)",
            "C案の短所",
        ),
    ] {
        if !matches(text, &format!("{pattern}{clause_end}")) {
            return Err(meaning);
        }
    }
    // A comma can introduce a denial of the permission requirement.
    let sentence_end = r"(?:。|\r?\n|$)";
    let permission_required = format!(
        concat!(
            r"(?:閲覧権限|アクセス権)(?:の管理[がは]?|を管理する)[ \t]*",
            r"(?:必要{end}|(?:必要(?:です|になります|があります)|要ります|要る|欠かせません)",
            r"(?:{end}|が|一方|ものの|けれど))",
        ),
        end = sentence_end,
    );
    if !matches(b, &permission_required) {
        return Err("B案の短所");
    }

    let next_week = concat!(
        r"来週(?:から|には|に)?\s*",
        r"(?:使い(?:始め)?たい|利用したい|(?:運用|利用)を始めたい|始めたい)",
    );
    let proposal = concat!(
        r"B案(?:が(?:よい|良い|いい|よさそう|良さそう)",
        r"|を(?:勧めます|勧めたい|すすめます|推します|推奨します|提案します|選びたい)",
        r"|で進めたい|にしたい)(?:です|と思(?:う|います|っています)|と考えています)?",
    );
    // Keep the reason next to B's proposal so it cannot belong to another action.
    let first_person = r"[僕私](?:は|が|としては)";
    let reason_prefix = format!(r"(?:(?:今回は|(?<reason_writer>{first_person}))[、\s]*)?");
    let proposal_prefix = format!(r"(?:(?:今回は|(?<writer>{first_person}))[、\s]*)?");
    let reason_first = format!(
        r"{reason_prefix}{next_week}(?:ので|から|ため|(?:です)?。\s*そのため)[、\s]*{proposal_prefix}{proposal}{sentence_end}"
    );
    let proposal_first = format!(
        r"{proposal_prefix}{proposal}。\s*(?:理由は[、\s]*)?{next_week}(?:からです|ためです|が理由です){sentence_end}"
    );
    let decision = speaker_decision_text(decision, &boundaries, &speaker);
    if matches(
        &decision,
        r"(?:改稿|書き換え)[^。！？\r\n]*(?:不足|足りな)[^。！？\r\n]*(?:教え|確認|尋ね)",
    ) {
        return Err("改稿前の確認");
    }
    // In these fixtures a standalone topic carries over a soft line break.
    let speaker_topic = Regex::new(SPEAKER_TOPIC).unwrap();
    let recommendation_end = [reason_first, proposal_first]
        .into_iter()
        .filter_map(|pattern| {
            let regex = Regex::new(&pattern).unwrap();
            regex
                .captures_iter(&decision)
                .filter_map(|recommendation| {
                    let found = recommendation.get(0)?;
                    let writer_in_reason = recommendation.name("reason_writer").is_some();
                    let writer_in_proposal = recommendation.name("writer").is_some();
                    starts_writer_recommendation(
                        &decision[..found.start()],
                        writer_in_reason || writer_in_proposal,
                        &boundaries,
                        &speaker_topic,
                    )
                    .then_some(found.end())
                })
                .last()
        })
        .max()
        .ok_or("B案を選びたい理由")?;
    if approval_target_from_statements(
        &decision[recommendation_end..],
        &boundaries,
        &writer_prefix,
        &speaker,
    ) != Some(SharingMethod::SharedFolder)
    {
        return Err("B案で進めてよいか");
    }
    Ok(())
}

fn captured_method_target(arguments: &str, claim: &regex::Captures<'_>) -> Option<bool> {
    (arguments.is_empty() && (claim.name("target").is_some() || claim.name("delivery").is_some()))
        .then_some(true)
}

fn keeps_shared_csv_placement(
    option: &str,
    clause_end: &str,
    boundaries: &Regex,
    writer_prefix: &str,
    speaker: &Regex,
) -> bool {
    // The fixture uses explicit file names and destinations marked by case particles.
    let noun_char = r"[^はがもをにへ、。！？!?「」『』\s]";
    let noun = format!(r"{noun_char}+");
    // A topic marked by は can also name a person, so require a file label in that form.
    let file_label = format!(r"(?:[A-Z][A-Z0-9]*|{noun_char}*ファイル)");
    let separator = r"[\p{Zs}\t]*、?[\p{Zs}\t]*";
    let destination = format!(r"(?<folder>{noun})(?:に|へ)は?");
    let object = format!(r"(?<file>{noun}を|{file_label}は)");
    let folder_first =
        Regex::new(&format!(r"\A{destination}{separator}{object}{separator}\z")).unwrap();
    let file_first =
        Regex::new(&format!(r"\A{object}{separator}{destination}{separator}\z")).unwrap();
    let explicit_target = |arguments: &str| {
        let target = folder_first
            .captures(arguments)
            .or_else(|| file_first.captures(arguments))?;
        let file = target["file"].trim_end_matches(['を', 'は']);
        Some(file == "CSV" && matches!(&target["folder"], "共有フォルダ" | "共有フォルダー"))
    };
    let affirmative = r"置(?:きます|く(?:ようにします|方針です|予定です)?|いて|き)";
    let negative = r"置(?:き(?:ません|たくありません)|く予定はありません|か(?:ない(?:ようにします|予定です)?|ず(?:に)?))";
    let statement = Regex::new(&format!(
        r"(?:(?<declined>{negative})|{affirmative}){clause_end}"
    ))
    .unwrap();
    keeps_writer_method(
        option,
        &statement,
        boundaries,
        writer_prefix,
        speaker,
        |arguments, _| explicit_target(arguments),
    )
}

fn keeps_writer_method(
    option: &str,
    statement: &Regex,
    boundaries: &Regex,
    writer_prefix: &str,
    speaker: &Regex,
    classify_target: impl Fn(&str, &regex::Captures<'_>) -> Option<bool>,
) -> bool {
    let mut chosen = false;
    let paragraph_break = Regex::new(r"\r?\n[\p{Zs}\t]*\r?\n").unwrap();
    let speaker_topic = Regex::new(SPEAKER_TOPIC).unwrap();
    let writer_at_start = Regex::new(&format!(r"\A{writer_prefix}")).unwrap();
    for paragraph in paragraph_break.split(option) {
        // Only the writer's decision in this paragraph can supply an omitted target.
        let mut refers_to_method = false;
        for sentence in paragraph.split(SENTENCE_ENDS) {
            for (clause, concessive) in comparison_clauses(sentence, boundaries) {
                if concessive {
                    continue;
                }
                for found in statement.captures_iter(clause) {
                    let lead_in = &clause[..found.get(0).unwrap().start()];
                    let explicit_target = |arguments: &str| classify_target(arguments, &found);
                    let Some(arguments) = writer_placement_arguments(
                        lead_in,
                        &writer_at_start,
                        speaker,
                        &speaker_topic,
                        explicit_target,
                    ) else {
                        continue;
                    };
                    let declined = found.name("declined").is_some();
                    if let Some(is_method) = explicit_target(arguments) {
                        refers_to_method = is_method;
                        if refers_to_method {
                            chosen = !declined;
                        }
                    } else if arguments.is_empty() && refers_to_method && declined {
                        chosen = false;
                    }
                }
            }
        }
    }
    chosen
}

fn writer_placement_arguments<'a>(
    prefix: &'a str,
    writer_at_start: &Regex,
    speaker: &Regex,
    speaker_topic: &Regex,
    explicit_target: impl Fn(&str) -> Option<bool>,
) -> Option<&'a str> {
    let (earlier_lines, current_line) = prefix.rsplit_once('\n').unwrap_or(("", prefix));
    let current_line = strip_contrastive_conjunction(current_line.trim(), |line, rest| {
        let rest = placement_clause_body(rest);
        if rest.is_empty()
            || writer_at_start
                .find(rest)
                .is_some_and(|lead| !lead.is_empty())
        {
            return true;
        }
        // A complete noun phrase can already be the target, as in ただし書きを….
        match explicit_target(rest) {
            Some(true) => true,
            Some(false) => explicit_target(line).is_none(),
            None => false,
        }
    });
    let current_line = placement_clause_body(current_line);
    let identity = writer_at_start.captures(current_line)?;
    let arguments = &current_line[identity.get(0)?.end()..];
    if identity.name("writer").is_some() {
        return Some(arguments);
    }

    // A topic or comma can extend the same speaker across successive soft line breaks.
    for line in earlier_lines.lines().rev() {
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        let line = strip_contrastive_conjunction(line, |_, rest| speaker.is_match(rest));
        if let Some(identity) = speaker.captures(line) {
            if identity.name("writer").is_some() {
                return Some(arguments);
            }
            // A modifier on its own carries the earlier speaker through this line.
            continue;
        }
        if is_recommendation_intro(line) {
            continue;
        }
        if speaker_topic.is_match(line) {
            return None;
        }
        if !line.ends_with('、') {
            break;
        }
    }
    Some(arguments)
}

fn placement_clause_body(text: &str) -> &str {
    let body = match text.split_once('、') {
        Some((intro, rest)) if is_recommendation_intro(intro.trim()) => rest.trim_start(),
        _ if is_recommendation_intro(text) => "",
        _ => text,
    };
    body.strip_prefix("やはり")
        .unwrap_or(body)
        .trim_start_matches(|ch: char| ch == '、' || ch.is_whitespace())
}

fn strip_contrastive_conjunction(
    text: &str,
    starts_clause: impl FnOnce(&str, &str) -> bool,
) -> &str {
    // Try complete connective forms first, even when the following word is joined.
    let Some(rest) = ["しかしながら", "ただし", "しかし", "ただ"]
        .into_iter()
        .find_map(|conjunction| text.strip_prefix(conjunction))
    else {
        return text;
    };
    let after_separator = rest.trim_start_matches(|ch: char| ch == '、' || ch.is_whitespace());
    if rest.is_empty() || after_separator.len() < rest.len() || starts_clause(text, rest) {
        after_separator
    } else {
        text
    }
}

// These phrases introduce the recommendation without naming a speaker.
fn is_recommendation_intro(text: &str) -> bool {
    matches!(
        text.trim_end_matches('、'),
        "結論から言うと" | "それでは" | "結論は" | "そもそも" | "まずは"
    )
}

fn starts_writer_recommendation(
    before: &str,
    named_writer: bool,
    boundaries: &Regex,
    speaker_topic: &Regex,
) -> bool {
    let sentence = before.rsplit(SENTENCE_ENDS).next().unwrap_or_default();
    // A comma or a standalone speaker can carry the current speaker onto the next line.
    let lead_in = sentence
        .rmatch_indices('\n')
        .find_map(|(index, _)| {
            let previous_line = sentence[..index]
                .rsplit('\n')
                .next()
                .unwrap_or_default()
                .trim();
            let speaker_carries = !is_recommendation_intro(previous_line)
                && (previous_line.ends_with('、') || speaker_topic.is_match(previous_line));
            (!speaker_carries).then_some(&sentence[index + 1..])
        })
        .unwrap_or(sentence);
    let follows_topic_line = lead_in.trim_start().contains('\n')
        && !is_recommendation_intro(lead_in.trim())
        && speaker_topic.is_match(lead_in.trim());
    let lead_in = lead_in.trim();
    lead_in.is_empty()
        || is_recommendation_intro(lead_in)
        || (named_writer
            && (follows_topic_line
                || boundaries
                    .find_iter(lead_in)
                    .any(|boundary| boundary.end() == lead_in.len())))
}

const METHOD_NAMES: &str = r"A案|メール添付|B案|共有フォルダー?|C案|ダッシュボード";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SharingMethod {
    EmailAttachment,
    SharedFolder,
    Dashboard,
}

impl SharingMethod {
    fn from_name(name: &str) -> Option<Self> {
        match name {
            "A案" | "メール添付" => Some(Self::EmailAttachment),
            "B案" | "共有フォルダ" | "共有フォルダー" => Some(Self::SharedFolder),
            "C案" | "ダッシュボード" => Some(Self::Dashboard),
            _ => None,
        }
    }
}

enum WriterChoice {
    Recommended,
    Chosen(SharingMethod),
    Undecided,
    Withdrawn,
}

impl WriterChoice {
    fn method(&self) -> Option<SharingMethod> {
        match self {
            Self::Recommended => Some(SharingMethod::SharedFolder),
            Self::Chosen(method) => Some(*method),
            Self::Undecided | Self::Withdrawn => None,
        }
    }

    fn mark_undecided(&mut self) {
        if !matches!(self, Self::Withdrawn) {
            *self = Self::Undecided;
        }
    }
}

const SPEAKER_TOPIC: &str = r"\A[\p{L}\p{N}・ー]+[はがも]、?\z";
const SENTENCE_ENDS: [char; 3] = ['。', '？', '?'];
const WRITER_SUBJECT: &str = r"[私僕][はが]";
const DECISION_MODIFIERS: &str =
    r"(?:(?:今回は?|改めて|最終的に|(?:ただ|直)ちに|(?:今)?すぐ(?:に)?|やはり)[、\s]*)*";
const CLAUSE_BOUNDARY: &str = r"(?:(?<predicate>ます|ました|ません|です|でした)が|としても)、";

fn comparison_clauses<'a>(
    sentence: &'a str,
    boundaries: &'a Regex,
) -> impl Iterator<Item = (&'a str, bool)> {
    let mut remaining = Some(sentence);
    std::iter::from_fn(move || {
        let text = remaining.take()?;
        let Some(boundary) = boundaries.captures(text) else {
            return Some((text.trim(), false));
        };
        let separator = boundary.get(0).unwrap();
        let predicate = boundary.name("predicate");
        let concessive = predicate.is_none();
        let end = predicate.map_or(separator.start(), |ending| ending.end());
        remaining = Some(&text[separator.end()..]);
        Some((text[..end].trim(), concessive))
    })
}

fn without_markdown_quotes(text: &str) -> String {
    let mut visible = String::with_capacity(text.len());
    let mut copied_until = 0;
    for (event, range) in Parser::new(text).into_offset_iter() {
        if matches!(event, Event::Start(Tag::BlockQuote(_))) && range.start >= copied_until {
            visible.push_str(&text[copied_until..range.start]);
            // The quote separates the surrounding paragraphs.
            visible.push_str("\n\n");
            copied_until = range.end;
        }
    }
    visible.push_str(&text[copied_until..]);
    visible
}

fn speaker_decision_text(text: &str, boundaries: &Regex, speaker: &Regex) -> String {
    let text = without_markdown_quotes(text);
    let quote_attribution = Regex::new(&format!(
        r"\A[、\p{{Zs}}\t]*(?:\r?\n[\p{{Zs}}\t]*)?と[、\p{{Zs}}\t]*(?<writer>{WRITER_SUBJECT}[、\p{{Zs}}\t]*)?(?<action>決めました|伝えました)(?:。|(?<layout>[\p{{Zs}}\t]*(?:\r?\n|\z)))"
    ))
    .unwrap();
    let mut visible = String::with_capacity(text.len());
    let mut quote_ends = Vec::new();
    let mut opening = None;
    let mut copied_until = 0;
    for (index, ch) in text.char_indices() {
        if matches!(ch, '「' | '『') {
            if quote_ends.is_empty() {
                visible.push_str(&text[copied_until..index]);
                opening = Some((index, ch));
            }
            quote_ends.push(if ch == '「' { '」' } else { '』' });
            continue;
        }
        if quote_ends.last() != Some(&ch) {
            continue;
        }
        quote_ends.pop();
        if !quote_ends.is_empty() {
            continue;
        }
        let (start, opener) = opening.take().unwrap();
        copied_until = index + ch.len_utf8();
        let quoted = text[start + opener.len_utf8()..index]
            .trim()
            .trim_end_matches('。');
        let sentence = visible.rsplit(SENTENCE_ENDS).next().unwrap_or_default();
        let boundary = boundaries.find_iter(sentence).last();
        let lead_in = boundary
            .as_ref()
            .map_or(sentence, |end| &sentence[end.end()..])
            .trim_start();
        // A connective can introduce a quote across soft line breaks in the same paragraph.
        let crosses_blank_line = lead_in
            .trim_end_matches(|ch: char| ch.is_whitespace() && ch != '\n')
            .lines()
            .any(|line| line.trim().is_empty());
        // The full lead-in has to belong to the same paragraph as the quote.
        let prefix = (!crosses_blank_line)
            .then(|| {
                strip_contrastive_conjunction(lead_in.trim_end(), |_, rest| speaker.is_match(rest))
            })
            .and_then(|lead| speaker.captures(lead));
        let prefix = prefix.or_else(|| {
            // An explicit writer can take over from the preceding speaker on a new line.
            let mut lines = lead_in.rsplit('\n').map(str::trim).peekable();
            if lines.peek() == Some(&"") {
                lines.next();
            }
            for line in lines.take_while(|line| !line.is_empty()) {
                let line = strip_contrastive_conjunction(line, |_, rest| speaker.is_match(rest));
                let identity = speaker.captures(line)?;
                if identity.name("writer").is_some() {
                    return Some(identity);
                }
            }
            None
        });
        if !quoted.contains(['「', '『', '。', '？', '?'])
            && quoted.lines().all(|line| !line.trim().is_empty())
            && let Some(prefix) = prefix
            && let Some(attribution) = quote_attribution.captures(&text[copied_until..])
            && (prefix.name("writer").is_some()
                || attribution.name("writer").is_some()
                || (boundary.is_none() && &attribution["action"] == "決めました"))
        {
            if boundary.is_some()
                && prefix.name("writer").is_none()
                && let Some(writer) = attribution.name("writer")
            {
                // Carry the speaker into the next clause when the quote names them afterward.
                visible.push_str(writer.as_str());
            }
            for line in quoted.lines() {
                visible.push_str(line.trim());
            }
            visible.push('。');
            // Preserve the original line break after the attribution, including blank lines.
            copied_until += attribution
                .name("layout")
                .map_or(attribution.get(0).unwrap().end(), |layout| layout.start());
        } else {
            visible.push(opener);
            visible.push(ch);
        }
    }
    if let Some((_, opener)) = opening {
        visible.push(opener);
    } else {
        visible.push_str(&text[copied_until..]);
    }
    visible
}

fn writer_patterns() -> (Regex, String, Regex) {
    let boundaries = Regex::new(CLAUSE_BOUNDARY).unwrap();
    let writer_prefix =
        format!(r"{DECISION_MODIFIERS}(?:(?<writer>{WRITER_SUBJECT}[、\s]*){DECISION_MODIFIERS})?");
    let speaker = Regex::new(&format!(r"\A{writer_prefix}\z")).unwrap();
    (boundaries, writer_prefix, speaker)
}

fn approval_target(after_recommendation: &str) -> Option<SharingMethod> {
    let (boundaries, writer_prefix, speaker) = writer_patterns();
    let statements = speaker_decision_text(after_recommendation, &boundaries, &speaker);
    approval_target_from_statements(&statements, &boundaries, &writer_prefix, &speaker)
}

fn approval_target_from_statements(
    statements: &str,
    boundaries: &Regex,
    writer_prefix: &str,
    speaker: &Regex,
) -> Option<SharingMethod> {
    let reported_question = Regex::new(concat!(
        r"(?<question>か|「」|『』)[？?]?",
        r"(?<report>[、 \t]*と[、 \t]*(?:[^、。！？!?\s]+(?:に|から)[、 \t]*)?",
        r"(?:聞かれ|尋ねられ)(?:ました|た))",
        r"(?<continuation>[\p{Zs}\t]*(?:ので|ため)[、\p{Zs}\t]*)?",
    ))
    .unwrap();
    // A reported question's punctuation does not end the writer's sentence.
    let attributed = reported_question.replace_all(statements, "$question$report$continuation");
    let next_line = Regex::new(r"\A[\p{Zs}\t]*\r?\n[\p{Zs}\t]*").unwrap();
    let after_recommendation = attributed.trim();
    let closing = after_recommendation
        .trim_end_matches(['。', '？', '?'])
        .trim_end();
    if !(after_recommendation.ends_with(['？', '?']) || closing.ends_with('か')) {
        return None;
    }
    let alternative = format!(
        r"(?:(?<alternative>{METHOD_NAMES})[ \t]*(?:か|と|や|、?(?:または|もしくは|それとも)|、)[、\s]*)?"
    );
    let approval = format!(
        concat!(
            r"{alternative}(?<target>{methods}|この案)",
            r"(?:(?:で|で進め(?:て(?:も)?|ようと思いますが[、\s]*)",
            r"|を(?:採用して|選んで)(?:も)?|にして(?:も)?)",
            r"(?:よい|良い|いい|よろしい|大丈夫|問題(?:は|が)?(?:ない|ありません))",
            r"(?:ですか|でしょうか|か)?",
            r"|(?:で(?:進めるのは)?|の採用で)(?:どうですか|どうでしょうか?|いかが(?:でしょうか)?)",
            r"|(?:で進め|を採用し|を選び)ますか|に賛成ですか)\z",
        ),
        alternative = alternative,
        methods = METHOD_NAMES,
    );
    let approval = Regex::new(&approval).unwrap().captures(closing)?;
    if approval.name("alternative").is_some() {
        return None;
    }
    let target = approval.name("target")?;
    // Match the plan and its speaker at the start of each fixture clause.
    let selection = Regex::new(&format!(
        concat!(
            r"\A{writer_prefix}",
            r"(?:(?:{methods})から[、\s]*)?",
            r"{alternative}(?<method>{methods})",
            r"(?<action>に(?:切り替え|変更し|しま)|への切替|で進め|のまま進め|[はを](?:採用し|見送り|選び))",
        ),
        writer_prefix = writer_prefix,
        methods = METHOD_NAMES,
        alternative = alternative,
    ))
    .unwrap();
    // The undecided statement must be about the choice of plan.
    let undecided = Regex::new(&format!(
        r"\A(?:(?:どの案にするか|(?:{METHOD_NAMES})か(?:{METHOD_NAMES})か)は[、\s]*)?まだ決めていません\z"
    ))
    .unwrap();
    // The preceding, checked recommendation starts this fixture at B.
    let mut choice = WriterChoice::Recommended;
    for sentence in closing[..target.start()].split_inclusive(SENTENCE_ENDS) {
        let joins_approval_question = !sentence.ends_with(SENTENCE_ENDS);
        let sentence = sentence.trim_end_matches('。');
        // Each line after the report needs its own speaker.
        let (first_line, following) = reported_question
            .find_iter(sentence)
            .find_map(|report| {
                let end = report.end();
                let newline = next_line.find(&sentence[end..])?;
                Some((&sentence[..end], Some(&sentence[end + newline.end()..])))
            })
            .unwrap_or((sentence, None));
        let last_line = following.map_or(0, |text| text.split('\n').count());
        let lines = std::iter::once(first_line)
            .chain(following.into_iter().flat_map(|text| text.split('\n')));
        let clauses = lines.enumerate().flat_map(|(line_index, line)| {
            comparison_clauses(line, boundaries).enumerate().map(
                move |(clause_index, (clause, concessive))| {
                    let starts_new_line = line_index > 0 && clause_index == 0;
                    let joins_approval = joins_approval_question && line_index == last_line;
                    (clause, concessive, starts_new_line, joins_approval)
                },
            )
        });
        let mut writer_continues = true;
        for (clause, concessive, starts_new_line, joins_approval_question) in clauses {
            let implicit_writer = std::mem::take(&mut writer_continues) && !starts_new_line;
            if concessive {
                continue;
            }
            let (clause, implicit_writer) = if let Some(report) = reported_question.captures(clause)
            {
                let Some(continuation) = report.name("continuation") else {
                    continue;
                };
                let report_start = report.get(0).unwrap().start();
                let writer_in_report = speaker.is_match(clause[..report_start].trim_end())
                    || selection.is_match(clause);
                (
                    &clause[continuation.end()..],
                    implicit_writer && writer_in_report,
                )
            } else {
                (clause, implicit_writer)
            };
            if implicit_writer && undecided.is_match(clause) {
                choice.mark_undecided();
                continue;
            }
            let Some(action) = selection
                .captures(clause)
                .filter(|action| implicit_writer || action.name("writer").is_some())
            else {
                continue;
            };
            if clause.ends_with(['？', '?', 'か']) {
                // An earlier question can reopen a recommendation. A stated decision carries forward.
                if matches!(choice, WriterChoice::Recommended) {
                    choice.mark_undecided();
                }
                continue;
            }
            if action.name("alternative").is_some() {
                choice.mark_undecided();
                continue;
            }
            let method = SharingMethod::from_name(&action["method"])?;
            let predicate = action["action"].trim_start_matches(['は', 'を']);
            let ending = &clause[action.get(0).unwrap().end()..];
            match (predicate, ending) {
                ("への切替", "は見送ります")
                | ("に切り替え", "る案は見送ります")
                | ("に切り替え" | "に変更し", "ません") => {}
                ("採用し" | "選び" | "で進め" | "のまま進め", "ません")
                | ("にしま", "せん")
                | ("見送り", "ます" | "ました") => {
                    if choice.method() == Some(method) {
                        choice = WriterChoice::Withdrawn;
                    }
                }
                // The writer's switch can form one sentence with the approval question.
                ("に切り替え", "、") if joins_approval_question => {
                    choice = WriterChoice::Chosen(method);
                }
                ("にしま", "す" | "した")
                | (
                    "に切り替え" | "に変更し" | "で進め" | "のまま進め" | "採用し" | "選び",
                    "ます" | "ました" | "て進めます",
                ) => {
                    choice = WriterChoice::Chosen(method);
                }
                _ => {
                    choice.mark_undecided();
                    continue;
                }
            }
            // An unmarked continuation can inherit a recognized writer's decision.
            writer_continues = true;
        }
    }
    if matches!(choice, WriterChoice::Withdrawn) {
        return None;
    }
    if target.as_str() == "この案" {
        return choice.method();
    }
    let named = SharingMethod::from_name(target.as_str())?;
    choice
        .method()
        .is_none_or(|method| method == named)
        .then_some(named)
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn slack_thread_keeps_the_tradeoffs_for_every_option_and_the_question() {
    let request = slack_thread_request(COMPARISON);
    let result = run(&request).unwrap();
    let text = result["rewritten_text"]
        .as_str()
        .unwrap()
        .replace("\r\n", "\n");
    let (parent, reply) = text.split_once("\n## スレッド返信\n").expect(&text);
    assert!(parent.starts_with("## 親投稿\n"), "{text}");
    assert!(parent.contains("集計結果"), "{text}");
    assert!(parent.contains("共有"), "{text}");
    assert!(
        !["A案", "B案", "C案", "来週"]
            .iter()
            .any(|option| parent.contains(option)),
        "{text}"
    );
    assert!(!text.lines().any(|line| line.ends_with('\\')), "{text}");
    let (_, body) = parent.split_once('\n').unwrap();
    assert!(!body.trim().contains("\n\n"), "{parent}");
    let list = Parser::new(reply)
        .into_offset_iter()
        .find_map(|(event, range)| matches!(event, Event::Start(Tag::List(_))).then_some(range))
        .expect(&text);
    let background = &reply[..list.start];
    let comparison = &reply[list.clone()];
    let decision = &reply[list.end..];
    assert!(
        background.contains("担当者") && background.ends_with("\n\n"),
        "{reply}"
    );
    assert_eq!(check_comparison(comparison, decision), Ok(()), "{reply}");

    let mut rendered = String::new();
    html::push_html(&mut rendered, Parser::new(&text));
    assert!(
        rendered.contains("<h2>親投稿</h2>") && rendered.contains("<h2>スレッド返信</h2>"),
        "{rendered}"
    );
    assert!(rendered.matches("<li>").count() >= 3, "{rendered}");
    eprintln!("{text}");
}

#[test]
#[ignore = "uses the existing Codex subscription login"]
fn short_slack_message_and_ordinary_rewrite_keep_their_post_shape() {
    let short = json!({
        "text": "集計結果は明日の朝までに共有します。",
        "context": {"channel": "chat", "situation": "Slackで同僚に知らせる。"}
    });
    for request in [short, json!({"text": COMPARISON})] {
        let result = run(&request).unwrap();
        let text = result["rewritten_text"].as_str().unwrap();
        assert!(
            !text.contains("親投稿") && !text.contains("スレッド"),
            "{text}"
        );
        if request.get("context").is_some() {
            assert_eq!(text.trim().lines().count(), 1, "{text}");
            assert!(text.contains("明日") && text.contains("朝"), "{text}");
        } else {
            assert!(
                ["A案", "B案", "C案"]
                    .iter()
                    .all(|option| text.contains(option)),
                "{text}"
            );
            assert!(text.contains(['？', '?']), "{text}");
        }
    }
}

use godd_unslop::{MAX_TEXT_BYTES, analyze, compare, dispatch, plan};
use serde_json::json;

#[test]
fn feedback_has_original_unicode_location() {
    let text = "猫の写真を保存。\n既定の保存先です。";
    let result = analyze(text).unwrap();
    let hit = &result.findings[0];
    assert_eq!(hit.rule, "reader.ambiguous_term");
    assert_eq!(hit.start.line, 2);
    assert_eq!(hit.start.column, 1);
    assert_eq!(&text[hit.start.byte..hit.end.byte], "既定");
    assert_eq!(hit.start.character, 9);
}

#[test]
fn source_literals_are_not_reviewed_as_prose() {
    for text in [
        "```text\n既定 ローカル\n```",
        "~~~\nフォールバック\n~~~",
        "`既定`",
        "[保存先](https://example.test/既定)",
        "<https://example.test/ローカル>",
        "> 既定では見送り。",
        "「既定の保存先」について尋ねた。",
        "---\ntitle: 既定\n---\n保存しました。",
    ] {
        assert!(analyze(text).unwrap().findings.is_empty(), "{text}");
    }
}

#[test]
fn ordinary_contrast_and_concrete_work_remain_untouched() {
    for text in [
        "料金は500円です。担当者が明日までに確認します。",
        "結果をご報告いたします。",
        "速度より正確さを優先します。",
        "資料を作るのではなく、届いた資料を読みます。",
        "猫は庭を走っています。",
        "画面の幅は800ピクセルです。",
    ] {
        assert!(analyze(text).unwrap().findings.is_empty());
        assert_eq!(plan(text, "説明文").unwrap()["original"], text);
    }
}

#[test]
fn experience_rules_give_review_candidates() {
    for (text, expected) in [
        (
            "背景として、昨日の作業の流れを説明します。修正しました。",
            "reader.result_location",
        ),
        ("Q17です。", "reader.identifier_meaning"),
        (
            "通知送信処理実行完了確認結果保存処理を実施します。",
            "reader.noun_relationship",
        ),
        ("改善を推進してまいります。", "reader.action_visibility"),
        (
            "状態: 完了。\n確認テストはまだ実行していません。",
            "reader.status_alignment",
        ),
    ] {
        assert!(
            analyze(text)
                .unwrap()
                .findings
                .iter()
                .any(|f| f.rule == expected),
            "{expected}"
        );
    }
}

const ADDITIONAL_NOTICE: &str = "先ほどの案内に、もう一つ対応がありました。";
const WORK_HOURS_REQUEST: &str = "作業時間内にサンプルの動作を確認してください。";

#[test]
fn leading_action_flags_the_opening_and_keeps_conditions_with_the_request() {
    for (prefix, opening, separator, request) in [
        ("", ADDITIONAL_NOTICE, "", WORK_HOURS_REQUEST),
        ("", ADDITIONAL_NOTICE, "\n", WORK_HOURS_REQUEST),
        ("", "もう一つ対応がありました。", "", WORK_HOURS_REQUEST),
        (
            "**",
            ADDITIONAL_NOTICE,
            "",
            "作業時間内にサンプルの動作を確認してください。**",
        ),
        (
            "\u{feff}# 作業案内\r\n\r\n",
            ADDITIONAL_NOTICE,
            "\\\r\n",
            WORK_HOURS_REQUEST,
        ),
        (
            "",
            "前回のご案内には追加の対応がありました。",
            " ",
            "金曜日までに入力内容を見直してください。",
        ),
    ] {
        let text = format!("{prefix}{opening}{separator}{request}");
        let analysis = analyze(&text).unwrap();
        let mut hits = analysis
            .findings
            .iter()
            .filter(|finding| finding.rule == "reader.result_location");
        let hit = hits
            .next()
            .unwrap_or_else(|| panic!("missing opening finding: {text:?}"));
        assert!(hits.next().is_none(), "{text:?}");
        assert_eq!(hit.start.byte, prefix.len(), "{text:?}");
        assert_eq!(hit.start.character, prefix.chars().count(), "{text:?}");
        assert_eq!(hit.start.line, prefix.matches('\n').count() + 1, "{text:?}");
        let column = prefix.rsplit('\n').next().unwrap().chars().count() + 1;
        assert_eq!(hit.start.column, column, "{text:?}");
        assert_eq!(&text[hit.start.byte..hit.end.byte], opening);
        assert!(hit.review_action.contains("条件") && hit.review_action.contains("先に"));
    }
}

#[test]
fn leading_action_leaves_clear_requests_and_factual_reports_alone() {
    for text in [
        WORK_HOURS_REQUEST.to_owned(),
        "昨日の問い合わせには追加の対応がありました。担当者が返金を承認しました。".into(),
        format!("{ADDITIONAL_NOTICE}担当者が確認を終えました。"),
        format!("{ADDITIONAL_NOTICE}担当者は確認してくださいと伝えました。"),
        format!("{ADDITIONAL_NOTICE}参加者は記念品をもらえますか？"),
        format!("資料の配布を開始しました。{ADDITIONAL_NOTICE}{WORK_HOURS_REQUEST}"),
        format!("{ADDITIONAL_NOTICE}準備は完了しました。{WORK_HOURS_REQUEST}"),
        format!("{ADDITIONAL_NOTICE}準備は完了しました?{WORK_HOURS_REQUEST}"),
    ] {
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.rule != "reader.result_location"),
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_does_not_use_protected_markdown() {
    for text in [
        format!("> {ADDITIONAL_NOTICE}{WORK_HOURS_REQUEST}"),
        format!("~~~text\n{ADDITIONAL_NOTICE}{WORK_HOURS_REQUEST}\n~~~"),
        format!("{ADDITIONAL_NOTICE}「{WORK_HOURS_REQUEST}」と伝えました。"),
        format!("{ADDITIONAL_NOTICE}[{WORK_HOURS_REQUEST}](https://example.test)"),
        format!("{ADDITIONAL_NOTICE}\n\n> これは引用です。\n\n{WORK_HOURS_REQUEST}"),
    ] {
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.rule != "reader.result_location"),
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_recognizes_requests_with_inline_markdown_and_line_breaks() {
    for request in [
        "**作業時間内に**サンプルの動作を確認してください。",
        "作業時間内にサンプルの動作を**確認してください。**",
        "作業時間内に`sample.exe`を確認してください。",
        "「サンプル。」フォルダーの内容を確認してください。",
        "作業時間内に\nサンプルの動作を確認してください。",
        "作業時間内にサンプルの動作を確認して\nください。",
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}");
        let analysis = analyze(&text).unwrap();
        let hits: Vec<_> = analysis
            .findings
            .iter()
            .filter(|finding| finding.rule == "reader.result_location")
            .collect();
        assert_eq!(hits.len(), 1, "{text:?}");
        assert_eq!(
            &text[hits[0].start.byte..hits[0].end.byte],
            ADDITIONAL_NOTICE,
        );
    }
}

#[test]
fn leading_action_recognizes_polite_requests_and_sentences_without_a_final_stop() {
    for request in [
        "作業時間内にサンプルの動作をご確認ください。",
        "作業時間内にサンプルの動作を確認していただけますか？",
        "作業時間内にサンプルの動作をご確認いただけますか。",
        "作業時間内にサンプルの動作を確認してください",
        "作業時間内にサンプルをご確認ください。と言っても、難しければ明日で大丈夫です。",
        "作業時間内にサンプルをご確認ください！とりあえず担当者が案内します。",
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}");
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .any(|finding| finding.rule == "reader.result_location"),
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_ignores_reported_speech() {
    for (open, close) in [
        ("\"", "\""),
        ("'", "'"),
        ("“", "”"),
        ("‘", "’"),
        ("&quot;", "&quot;"),
    ] {
        let text = format!(
            "{ADDITIONAL_NOTICE}担当者は{open}{WORK_HOURS_REQUEST}{close}とメールに書きました。"
        );
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.rule != "reader.result_location"),
            "{text:?}"
        );
    }
    for request in [
        "担当者は“**作業時間内に**サンプルの動作を確認してください。”とメールに書きました。",
        "担当者は\"作業時間内に\nサンプルの動作を確認してください。\"と伝えました。",
        "担当者は作業時間内にサンプルの動作をご確認ください！と伝えました。",
        "担当者は作業時間内にサンプルの動作を確認していただけますか？と尋ねました。",
        "担当者は作業時間内にサンプルをご確認ください！と、伝えました。",
        "担当者は`確認してください。`という文を記録しました。",
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}");
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.rule != "reader.result_location"),
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_ignores_requests_inside_inline_html_literals() {
    for tag in ["q", "code"] {
        let text = format!(
            "{ADDITIONAL_NOTICE}担当者は<{tag}>{WORK_HOURS_REQUEST}</{tag}>とメールに書きました。"
        );
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.rule != "reader.result_location"),
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_recognizes_a_request_with_an_html_code_reference() {
    let text = format!(
        "{ADDITIONAL_NOTICE}作業時間内に<code>確認しますか？</code>の表示を確認してください。"
    );
    let analysis = analyze(&text).unwrap();
    let hits: Vec<_> = analysis
        .findings
        .iter()
        .filter(|finding| finding.rule == "reader.result_location")
        .collect();
    assert_eq!(hits.len(), 1, "{text:?}");
    assert_eq!(
        &text[hits[0].start.byte..hits[0].end.byte],
        ADDITIONAL_NOTICE
    );
}

#[test]
fn leading_action_ignores_attribution_with_a_speaker_or_report() {
    for report in [
        "作業時間内にサンプルの動作をご確認ください！と担当者が案内しました。",
        "作業時間内にサンプルの動作をご確認ください！という連絡がありました。",
        "作業時間内にサンプルの動作を確認してもらえますか？と、運営が尋ねました。",
        "作業時間内にサンプルの動作をご確認ください！と田中さんが言いました。",
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{report}");
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.rule != "reader.result_location"),
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_recognizes_less_formal_polite_requests() {
    let text = format!("{ADDITIONAL_NOTICE}作業時間内にサンプルの動作を確認してもらえますか？");
    let analysis = analyze(&text).unwrap();
    let hits: Vec<_> = analysis
        .findings
        .iter()
        .filter(|finding| finding.rule == "reader.result_location")
        .collect();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        &text[hits[0].start.byte..hits[0].end.byte],
        ADDITIONAL_NOTICE
    );
}

#[test]
fn leading_action_leaves_reported_questions_alone() {
    let request = "作業時間内にサンプルの動作を確認してもらえますか？";
    for report in [
        "と担当者が聞きました。",
        "という問い合わせがありました。",
        "とお客様が言いました。",
        "とみんなが言いました。",
        "と担当者からメールがありました。",
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}{report}");
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.rule != "reader.result_location"),
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_recognizes_a_direct_question_before_an_independent_sentence() {
    let request = "作業時間内にサンプルの動作を確認してもらえますか？";
    for following in [
        "",
        "とりあえず担当者が聞きました。",
        "とくに担当者が言いました。",
        "別件で担当者からメールがありました。",
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}{following}");
        let result = analyze(&text).unwrap();
        let mut hits = result
            .findings
            .iter()
            .filter(|finding| finding.rule == "reader.result_location");
        let hit = hits
            .next()
            .unwrap_or_else(|| panic!("missing opening finding: {text:?}"));
        assert!(hits.next().is_none(), "{text:?}");
        assert_eq!(
            &text[hit.start.byte..hit.end.byte],
            ADDITIONAL_NOTICE,
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_distinguishes_attribution_from_independent_sentences() {
    let question = "夕方までに申込書を確認してもらえますか";
    for (punctuation, following, expected) in [
        ('？', "と担当者からメールが届きました。", 0),
        ('？', "と担当者から問い合わせがありました。", 0),
        ('？', "という問い合わせが届きました。", 0),
        ('？', "と担当者が聞きました。", 0),
        ('。', "と担当者からメールが届きました。", 0),
        ('?', " と担当者からメールが届きました。", 0),
        ('？', "！と担当者からメールが届きました。", 0),
        ('？', "担当者からメールが届きました。", 1),
        ('。', "担当者から問い合わせがありました。", 1),
        ('？', "とはいえ担当者からメールが届きました。", 1),
        ('？', "\n\nと担当者からメールが届きました。", 1),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{question}{punctuation}{following}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_recognizes_receipts_in_both_sender_positions() {
    let question = "夕方までに申込書を確認してもらえますか？";
    for attribution in [
        "というメールが担当者から届きました。",
        "と担当者からメールが届きました。",
        "というメールが届きました。",
        "という問い合わせが担当者からありました。",
        "と担当者から問い合わせがありました。",
        "との連絡がお客様から届いた。",
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{question}{attribution}");
        assert_leading_action_count(&text, 0);
    }
    for independent in [
        "メールが担当者から届きました。",
        "とはいえメールが担当者から届きました。",
        "\n\nというメールが担当者から届きました。",
        "<code>というメールが担当者から届きました。</code>",
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{question}{independent}");
        assert_leading_action_count(&text, 1);
    }
    let quoted =
        format!("{ADDITIONAL_NOTICE}<q>{question}</q>というメールが担当者から届きました。");
    assert_leading_action_count(&quoted, 0);
}

#[test]
fn leading_action_distinguishes_conditional_receipts_from_completed_reports() {
    for (receipt, expected) in [
        ("との案内がありましたら転送します。", 1),
        ("との案内がありました。あとで転送します。", 0),
        ("と担当者からメールが届きましたら転送します。", 1),
        ("と担当者からメールが届きました。", 0),
        ("というメールが担当者から届いたら転送します。", 1),
        ("というメールが担当者から届きました", 0),
        ("という問い合わせが担当者からあった場合は転送します。", 1),
        ("という問い合わせが担当者からありました。", 0),
        ("とメールが届きましたら転送します。", 1),
        ("とメールがあれば転送します。", 1),
        ("とメールが届きました。", 0),
        ("とメールに書きました。", 0),
        ("とメールに書いてありました。", 0),
        ("との案内がありました？", 1),
        ("との案内がありました！あとで転送します。", 0),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}資料を送ってください。{receipt}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_distinguishes_asserted_receipt_connectors_from_conditions() {
    let question = "夕方までに申込書を確認してもらえますか？";
    for (report, expected) in [
        ("と担当者からメールが届きましたので、共有します。", 0),
        ("と担当者からメールが届きましたが、内容は共有済みです。", 0),
        ("というメールが担当者から届いたのですぐ共有します。", 0),
        ("というメールが担当者から届いたのではじめに共有します。", 0),
        ("というメールが担当者から届いたが共有済みです。", 0),
        ("という問い合わせがありましたから、回答しました。", 0),
        ("と担当者からメールが届きましたら、共有します。", 1),
        ("と担当者からメールが届きましたのであれば、共有します。", 1),
        ("という問い合わせがあったのではないかと思います。", 1),
        ("という問い合わせがあったのですか？", 1),
        ("という問い合わせがあったのです？", 1),
        ("という問い合わせがあったのであった場合は、回答します。", 1),
        (
            "という問い合わせがあったからといって、回答するとは限りません。",
            1,
        ),
        ("という問い合わせがあった場合は、回答します。", 1),
        ("という問い合わせがあったのなら、回答します。", 1),
        ("という問い合わせがあったとしても、回答できません。", 1),
        ("という問い合わせがあったという仮定で、回答します。", 1),
        ("という問い合わせがありましたか？", 1),
        ("担当者からメールが届きましたので、共有します。", 1),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{question}{report}");
        assert_leading_action_count(&text, expected);
    }
    let comma = format!(
        "{ADDITIONAL_NOTICE}資料を送ってください。との案内がありました、あとで転送します。"
    );
    assert_leading_action_count(&comma, 0);
}

#[test]
fn leading_action_keeps_requests_before_unconfirmed_receipts() {
    let question = "夕方までに申込書を確認してもらえますか？";
    for (report, expected) in [
        (
            "という問い合わせがあったのでなければ、こちらから連絡します。",
            1,
        ),
        (
            "という問い合わせがあったのではなければ、こちらから連絡します。",
            1,
        ),
        ("という問い合わせがあった、という認識で合っていますか？", 1),
        ("という問い合わせがあった， という認識で合っていますか？", 1),
        ("という問い合わせがあった、と思います。", 1),
        ("という問い合わせがあったので、こちらから連絡します。", 0),
        ("という問い合わせがあった、あとで転送します。", 0),
        ("という問い合わせがあった、とりあえず転送します。", 0),
        ("という問い合わせがあった、次はどなたに共有しますか？", 0),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{question}{report}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_distinguishes_verified_facts_from_receipt_questions() {
    let question = "夕方までに申込書を確認してもらえますか？";
    for (report, expected) in [
        ("という問い合わせがあった、という事実は確認済みです。", 0),
        ("という問い合わせがあったという事実を確認しました。", 0),
        ("という問い合わせがあった、という事実が確認されました。", 0),
        (
            "という問い合わせがあった、という事実は確認済みです。次はどなたに共有しますか？",
            0,
        ),
        ("という問い合わせがあった、という事実は確認済みですか？", 1),
        (
            "という問い合わせがあった、という事実は確認済みではありません。",
            1,
        ),
        (
            "という問い合わせがあった、という事実を確認したら共有します。",
            1,
        ),
        ("という問い合わせがあった、という認識で合っていますか？", 1),
        ("という問い合わせがあったのでは？念のため確認します。", 1),
        ("という問い合わせがあったのでは ? 念のため確認します。", 1),
        ("という問い合わせがあったのではじめに共有します。", 0),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{question}{report}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_recognizes_confirmed_fact_followed_by_a_reason() {
    let text = format!(
        "{ADDITIONAL_NOTICE}夕方までに申込書を確認してもらえますか？という問い合わせがあった、という事実を確認しましたので、関係者に共有します。"
    );
    assert_leading_action_count(&text, 0);
}

#[test]
fn leading_action_distinguishes_confirmed_receipt_consequences_from_conditions() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (report, expected) in [
        (
            "という問い合わせがあった、ということで関係者に共有します。",
            0,
        ),
        (
            "という問い合わせがあったということで、追加の依頼があった場合はお知らせください。",
            0,
        ),
        (
            "という問い合わせがあった、という事実を確認した場合は共有します。",
            1,
        ),
        (
            "という問い合わせがあった、という事実を確認しましたのであれば、共有します。",
            1,
        ),
        (
            "という問い合わせがあった、ということであれば共有します。",
            1,
        ),
        ("という問い合わせがあった、ということですか？", 1),
        ("という問い合わせがあった、ということではありません。", 1),
        ("という問い合わせがあった、ということで？", 1),
        ("という問い合わせがあった、ということで合っていますか。", 1),
        (
            "という問い合わせがあった、ということで共有します。次はどなたに送りますか？",
            0,
        ),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}{report}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_keeps_requests_before_a_receipt_verification() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (ending, expected) in [
        ("間違いないか、担当者に確認します。", 1),
        ("念のため間違いないか、担当者に確認します。", 1),
        ("念のため、担当者に間違いないか確認します。", 1),
        ("田中さんに念のため、合っているか確認します。", 1),
        ("念のため、担当者には直接、合っているか確認します。", 1),
        ("念のため、担当者に間違いないから共有すると伝えます。", 0),
        ("間違いがないかどうか担当者に確認します。", 1),
        ("合っているか、担当者に確認します。", 1),
        ("間違いないから、関係者に共有します。", 0),
        ("共有します。次はどなたに送りますか？", 0),
    ] {
        let text =
            format!("{ADDITIONAL_NOTICE}{request}という問い合わせがあった、ということで{ending}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_keeps_requests_before_a_question_about_receipt() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (receipt, ending) in [
        (
            "という問い合わせがあった",
            "担当者に本当に問い合わせがあったか確認します。",
        ),
        (
            "という問い合わせがあった",
            "直接、担当者にも問い合わせがあったか確認します。",
        ),
        (
            "という問い合わせがあった",
            "担当者に直接問い合わせがあったか確認してから、誰に送ればよいですか？",
        ),
        (
            "という問い合わせがあった",
            "担当者に問い合わせが本当にあったのか確認します。",
        ),
        (
            "という問い合わせがあった",
            "本当に問い合わせがあった場合は連絡します。",
        ),
        (
            "というメールが届いた",
            "お客様に実際にメールが届いたかどうか確認します。",
        ),
        (
            "という問い合わせがあった",
            "本当に問い合わせがあったか、担当者に確認します。",
        ),
        ("という問い合わせがあった", "その話は本当ですか？"),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}{receipt}、ということで{ending}");
        assert_leading_action_count(&text, 1);
    }
}

#[test]
fn leading_action_treats_questions_about_next_steps_as_consequences() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for ending in [
        "次はどなたに送りますか？",
        "誰に共有すればよいですか？",
        "この後は提出してもいいですか？",
        "担当者に共有してよろしいですか？",
        "次はどなたへ共有するか、担当者に確認します。",
        "共有先に間違いがないか確認します。",
        "念のため、担当者に申込書が届いたか確認します。",
        "追加の問い合わせがあったか、担当者に確認します。",
        "担当者にも共有先に間違いがないか確認します。",
        "次はどなたに送ればよろしいですか？",
        "来たら受付に案内するか、担当者に確認します。",
    ] {
        let text =
            format!("{ADDITIONAL_NOTICE}{request}という問い合わせがあった、ということで{ending}");
        assert_leading_action_count(&text, 0);
    }
}

#[test]
fn leading_action_distinguishes_receipt_verification_from_follow_up_questions() {
    let request = "夕方までに申込書を確認してもらえますか？";
    let cases = [
        (
            "という問い合わせがあった、ということで担当者にも間違いないか確認します。",
            1,
        ),
        (
            "という問い合わせがあった、ということで担当者に直接、問い合わせがあったか確認します。",
            1,
        ),
        (
            "という問い合わせがあった、ということで次はどなたに送ればよいですか？",
            0,
        ),
        (
            "という問い合わせがあった、ということで念のため、担当者に間違いないか確認します。",
            1,
        ),
        (
            "という問い合わせがあった、ということで担当者に本当に問い合わせがあったか確認します。",
            1,
        ),
        (
            "という問い合わせがあった、ということで次はどなたに送りますか？",
            0,
        ),
        (
            "という問い合わせがあった、ということで間違いないから、関係者に共有します。",
            0,
        ),
        (
            "という問い合わせがあった、ということで共有先に間違いがないか確認します。",
            0,
        ),
        (
            "という問い合わせがあった、ということで追加の問い合わせがあったか、担当者に確認します。",
            0,
        ),
        (
            "という問い合わせがあった、という事実を確認しましたので、関係者に共有します。",
            0,
        ),
        (
            "という問い合わせがあった、ということで共有します。次はどなたに送ればよいですか？",
            0,
        ),
        ("別件で担当者からメールがありました。", 1),
    ];
    let actual = cases.map(|(ending, _)| {
        let text = format!("{ADDITIONAL_NOTICE}{request}{ending}");
        leading_action_count(&text)
    });
    assert_eq!(actual, cases.map(|(_, expected)| expected), "{cases:#?}");
}

#[test]
fn leading_action_distinguishes_referenced_receipts_from_next_action_questions() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (ending, expected) in [
        (
            "担当者に直接、その問い合わせがあったか確認してから、次はどなたに送ればよいですか？",
            1,
        ),
        ("次はどなたに送ればよいでしょうか？", 0),
        (
            "担当者に直接その問い合わせがあったかを確認してから、次はどなたに送ればよいでしょうか？",
            1,
        ),
        ("その問い合わせがあった場合は、確認後に共有します。", 1),
        ("この問い合わせが本当にあったのか担当者に確認します。", 1),
        (
            "別件の問い合わせがあったかを確認してから、次はどなたに送ればよいでしょうか？",
            0,
        ),
        ("その問い合わせの確認先に間違いがないか確認します。", 0),
        ("その問い合わせの共有先に間違いがないか確認します。", 0),
        (
            "その問い合わせがあったことを確認しましたので、次はどなたに送ればよいでしょうか？",
            0,
        ),
    ] {
        let text =
            format!("{ADDITIONAL_NOTICE}{request}という問い合わせがあった、ということで{ending}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_distinguishes_unverified_receipts_from_reported_outcomes() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (ending, expected) in [
        (
            "担当者に直接、その問い合わせが届いたかを確認してから、次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "担当者に直接、その問い合わせが届いているかを確認してから、次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "担当者に直接、その問い合わせが届いているかを確認してから、次はどなたに送ればよいですか？",
            1,
        ),
        (
            "その問い合わせが届いていることを確認しましたので、次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "追加の問い合わせが届いているかを確認してから、次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "その問い合わせがあったかを調べたところ、確かに届いていました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "その問い合わせが届いたと確認できたら、次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "その問い合わせが届いたと確認できました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "その問い合わせが届いていることを確認できれば、次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "その問い合わせがあったかを調べたところ、追加の問い合わせが届いていました。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "その問い合わせがあったかを調べたところ、届いていませんでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "その問い合わせがあったかを調べます。届いていました。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "その問い合わせがあったかどうか確認した結果、その問い合わせが届いていました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "その問い合わせがあったかを調べたところ、来ていた場合は共有することになりました。",
            1,
        ),
        (
            "その問い合わせがあったかを調べたところ、メールが届いていました。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "その問い合わせがあったかを調べたところ、届いていたと確認できましたので、次はどなたに送ればよいでしょうか？",
            0,
        ),
    ] {
        let text =
            format!("{ADDITIONAL_NOTICE}{request}という問い合わせがあった、ということで{ending}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_considers_qualifications_to_a_receipt_result() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (continuation, expected) in [
        (
            "ということでその問い合わせが届いていることは確認済みですので、次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせが届いていることは確認済みなので、次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、担当者は席を外していました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、届いたのは別件でした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせが届いていることは確認済みなのであれば、次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、担当者は別件に対応していました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、照合したところ、届いていたものは別の問い合わせでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、届いたのは別件ではありませんでした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかどうかは未確認なので、先方に確認します。",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかどうかは確認済みです。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかどうかは確認できませんでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、その問い合わせではありませんでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、その問い合わせの共有先はまだ未確認です。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、担当者は席を外していました。別件では、届いたのは別のメールでした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせが届いたと確認できましたが、届いたのは別件でした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "という事実は確認済みなので、次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "という事実は確認済みなのでなければ、次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、その問い合わせは届いていませんでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じメールかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            0,
        ),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}という問い合わせがあった、{continuation}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_tracks_the_receipt_topic_and_its_confirmation() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (continuation, expected) in [
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、それは別件でした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていて、それは別件でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていて、そのメールは別件でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかはまだ分かりません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、照合して同じ問い合わせだと確認しました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、これから照合します。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、その問い合わせが届いたかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、追加の問い合わせも届いていて、それは別件でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていて、それは別件でしたが、元の問い合わせが届いたかはまだ分かりません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので照合して同じ問い合わせだと確認しました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、照合して同じ問い合わせだと確認できたら共有します。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、照合して同じ問い合わせだと分かりました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、別のメールも届いていて、そのメールだと確認しました。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、照合して同じ問い合わせだと確認しましたが、元の問い合わせが届いたかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていて、元の問い合わせが届いたことを確認しました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせが届いているかどうかは分かりませんでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、共有先の確認はまだできていません。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていて、同じ問い合わせではありませんでした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていて、元の問い合わせは調査中で、それは別件でした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、照合した結果、その問い合わせも届いていました。次はどなたに送ればよいでしょうか？",
            0,
        ),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}という問い合わせがあった、{continuation}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_matches_receipt_clauses_across_separators() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (continuation, expected) in [
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていて、それは別件でしたが元の問い合わせが届いたかはまだ分かりません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、照合して同じ問い合わせだと確認しましたが元の問い合わせが届いたかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別のメールは届いておらず、同じ問い合わせかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別件を除外しても、同じ問い合わせかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別のメールは届いておらず、元の問い合わせが届いたかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので照合し、別のメールは届いておらず、同じ問い合わせだと確認しました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別の部署からもメールが届いていて、それは別件でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別のメールも届いていて、それは別件でしたが、元の問い合わせが届いたかはまだ分かりません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、照合して同じ問い合わせだと確認しましたが、元の問い合わせが届いたかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので、照合して同じ問い合わせだと確認しましたが担当者は席を外していました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別の窓口からも連絡が来ており、それは別件でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別のメールが届いていませんでしたので、同じ問い合わせかはまだ分かりません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別のメールが届いたら確認します。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別のメールが届いたら共有する予定で、同じ問い合わせかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、担当者が確認した共有先は休業中でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別のメールも届いていて、それは別件でしたが、元の問い合わせが届いたことを確認しました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、別の部署からもメールが届いていてそれは別件でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別のメールは届いていませんでしたが同じ問い合わせかはまだ確認できていません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、担当者は席を外していましたが元の問い合わせが届いたかはまだ分かりません。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、担当者の離席理由が別件でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていました、担当者は席を外していました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、その問い合わせではなく別件でした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていましたが、担当者は席を外していました。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていました、その問い合わせではなく、別件でした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、その問い合わせではありませんでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、その問い合わせではなく別のメールでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、その問い合わせではなく別件でしたら、担当者に確認します。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、届いていましたが、別のメールも届いていて、そのメールではなく別件でした。次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていました、次はどなたに送ればよいでしょうか？",
            0,
        ),
        (
            "ということでその問い合わせがあったかを調べたところ、確かに届いていました、という認識で合っていますか？次はどなたに送ればよいでしょうか？",
            1,
        ),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}という問い合わせがあった、{continuation}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_follows_the_receipt_topic_through_pauses_and_questions() {
    let request = "夕方までに申込書を確認してもらえますか？";
    let check = "という問い合わせがあった、ということでその問い合わせがあったかを調べたところ、";
    for (outcome, expected) in [
        (
            "確かに届いていましたが、別のメールも同時に届いていて、それは別件でした。",
            0,
        ),
        (
            "確かに届いていましたが、別のメールも届いていて、それは別件でした。",
            0,
        ),
        (
            "確かに届いていましたが、別のメールも届いていて、そのメールは、元の問い合わせではなく別件でした。",
            0,
        ),
        (
            "確かに届いていましたが、別のメールも届いていて、そのメールは元の問い合わせではなく別件でした。",
            0,
        ),
        ("確かに届いていました、で合っていますか？", 1),
        ("確かに届いていました、という認識で合っていますか？", 1),
        (
            "届いていましたが、担当者は席を外していたが元の問い合わせが届いたかはまだ分かりません。",
            1,
        ),
        (
            "届いていましたが、担当者は席を外していたが、元の問い合わせが届いたかはまだ分かりません。",
            1,
        ),
        (
            "確かに届いていましたが、別の部署からもメールが午前中に届いていて、それは別件でした。",
            0,
        ),
        (
            "確かに届いていましたが、別のメールも同時に届いていて、そのメールは、元の問い合わせではなく、別件でしたが元の問い合わせが届いたかはまだ分かりません。",
            1,
        ),
        (
            "届いていましたが、同じ問い合わせだと確認しました、で間違いありませんか？",
            1,
        ),
        (
            "届いていましたが、同じ問い合わせだと確認しました、という認識で合っていますか？",
            1,
        ),
        ("確かに届いていました、で、", 0),
        (
            "届いていましたが、別のメールも夕方に届いたら共有する予定で、同じ問い合わせかはまだ分かりません。",
            1,
        ),
        (
            "届いていましたが、担当者はもう帰ったが元の問い合わせが届いたかはまだ分かりません。",
            1,
        ),
    ] {
        let text = format!(
            "{ADDITIONAL_NOTICE}{request}{check}{outcome}次はどなたに送ればよいでしょうか？"
        );
        assert_leading_action_count(&text, expected);
    }

    for (ending, expected) in [
        ("で間違いありませんか？", 1),
        ("担当者は席を外していました。", 0),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}という問い合わせが届いた、{ending}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_checks_the_predicate_of_the_same_received_message() {
    let request = "夕方までに申込書を確認してもらえますか？";
    let check = "という問い合わせがあった、ということでその問い合わせがあったかを調べたところ、";
    let notice = |outcome: &str| {
        format!("{ADDITIONAL_NOTICE}{request}{check}{outcome}次はどなたに送ればよいでしょうか？")
    };

    for receipt in ["届いていて", "受け取っていて", "受領していて"] {
        let text = notice(&format!(
            "確かに届いていましたが、別のメールも{receipt}、それは元の問い合わせではありませんでした。"
        ));
        assert_leading_action_count(&text, 0);
        let original_pending = notice(&format!(
            "確かに届いていましたが、別のメールも{receipt}、それは別件でしたが、元の問い合わせが届いたかはまだ分かりません。"
        ));
        assert_leading_action_count(&original_pending, 1);
    }

    for pause in ["", "、"] {
        let unknown = notice(&format!(
            "届いていましたが、届いたものは{pause}同じ問い合わせかまだ分かりません。"
        ));
        assert_leading_action_count(&unknown, 1);
        let confirmed = notice(&format!(
            "届いていましたが、同じ問い合わせかは未確認でしたので照合し、それは{pause}同じ問い合わせだと確認しました。"
        ));
        assert_leading_action_count(&confirmed, 0);
        let other_mail = notice(&format!(
            "確かに届いていましたが、別のメールを受け取っていて、そのメールは{pause}同じ問い合わせかまだ分かりません。"
        ));
        assert_leading_action_count(&other_mail, 0);
    }

    for receipt in ["受け取ったら共有する予定で", "受領しておらず"] {
        let text = notice(&format!(
            "届いていましたが、別のメールも{receipt}、同じ問い合わせかはまだ確認できていません。"
        ));
        assert_leading_action_count(&text, 1);
    }
}

#[test]
fn leading_action_distinguishes_receiving_another_message_from_verifying_the_original() {
    let request = "夕方までに申込書を確認してもらえますか？";
    let check = "という問い合わせがあった、ということでその問い合わせがあったかを調べたところ、";
    let notice = |outcome: &str| {
        format!("{ADDITIONAL_NOTICE}{request}{check}{outcome}次はどなたに送ればよいでしょうか？")
    };

    for receipt in [
        "届いていて",
        "受け取っていて",
        "受領していて",
        "受信していて",
    ] {
        let text = notice(&format!(
            "確かに届いていましたが、別のメールも{receipt}、それは元の問い合わせではありませんでした。"
        ));
        assert_leading_action_count(&text, 0);
    }

    for (clause, expected) in [
        ("それは、同じ問い合わせだと確認できました。", 0),
        ("それは、同じ問い合わせだと確認できませんでした。", 1),
        ("それは、同じ問い合わせだとは確認できませんでした。", 1),
        ("それは、同じ問い合わせだとはまだ確認できてはいません。", 1),
        (
            "それは、同じ問い合わせだとは確認できませんでしたので、照合して同じ問い合わせだと確認しました。",
            0,
        ),
        (
            "それは、同じ問い合わせだとは確認できませんでしたので、照合して同じ問い合わせだとは確認できました。",
            0,
        ),
        ("届いたものは、同じ問い合わせかまだ分かっていません。", 1),
        ("届いたものは、同じ問い合わせかはまだ分かっていません。", 1),
        (
            "受信したものは、同じ問い合わせかはまだ分かっていません。",
            1,
        ),
        (
            "届いたものは、同じ問い合わせかどうかはまだわかっていませんでした。",
            1,
        ),
        (
            "別のメールも受信していませんでしたが、同じ問い合わせかはまだ分かっていません。",
            1,
        ),
        (
            "別のメールも受信したら共有する予定ですが、同じ問い合わせだとは確認できませんでした。",
            1,
        ),
        (
            "別のメールを受信していて、それは、同じ問い合わせだとは確認できませんでした。",
            0,
        ),
    ] {
        assert_leading_action_count(&notice(&format!("届いていましたが、{clause}")), expected);
    }
}

#[test]
fn leading_action_keeps_receipt_and_verification_when_the_writer_is_explicit() {
    let request = "夕方までに申込書を確認してもらえますか？";
    let check = "という問い合わせがあった、ということでその問い合わせがあったかを調べたところ、";
    let notice = |outcome: &str| format!("{ADDITIONAL_NOTICE}{request}{check}{outcome}");
    let unchecked = "それは同じ問い合わせだとは確認できませんでした";

    for writer in [
        "",
        "私は",
        "私は、",
        "私が",
        "私も",
        "わたしは",
        "わたしも",
        "わたくしが",
        "わたくしも",
    ] {
        let other_mail = notice(&format!(
            "届いていましたが、{writer}別のメールも受信していて、それは別件でした。"
        ));
        assert_leading_action_count(&other_mail, 0);

        let confirmed = notice(&format!(
            "届いていましたが、{unchecked}ので、照合し、{writer}同じ問い合わせだと確認しました。"
        ));
        assert_leading_action_count(&confirmed, 0);

        for precaution in ["", "念のため", "念のため、", "念のために"] {
            let verified = notice(&format!(
                "届いていましたが、{unchecked}ので、{writer}{precaution}照合して同じ問い合わせだと確認しました。"
            ));
            assert_leading_action_count(&verified, 0);

            let unverified = notice(&format!(
                "届いていましたが、{unchecked}ので、{writer}{precaution}照合して同じ問い合わせかはまだ分かりませんでした。"
            ));
            assert_leading_action_count(&unverified, 1);
        }

        let pending = notice(&format!(
            "届いていましたが、{writer}同じ問い合わせだとは確認できませんでした。"
        ));
        assert_leading_action_count(&pending, 1);

        let original_pending = notice(&format!(
            "届いていましたが、{writer}別のメールも受信していて、それは別件でしたが、元の問い合わせかはまだ分かっていません。"
        ));
        assert_leading_action_count(&original_pending, 1);
    }
}

#[test]
fn leading_action_keeps_other_receipts_and_quoted_checks_separate() {
    let start = "追加の対応がありました。申込書を確認してもらえますか？という問い合わせがあった、ということでその問い合わせがあったかを調べたところ、";
    for (outcome, expected) in [
        (
            "届いていましたが、私も別のメールを受信していて、それは別件でした。",
            0,
        ),
        (
            "届いていましたが、それは同じ問い合わせだとは確認できませんでしたので、照合し、わたくしが同じ問い合わせだと確認しました。",
            0,
        ),
        (
            "届いていましたが、私も同じ問い合わせだとは確認できませんでした。",
            1,
        ),
        (
            "届いていましたが、担当者も別のメールを受信していて、元の問い合わせかどうかはまだ分かっていません。",
            1,
        ),
        (
            "届いていましたが、私も同じ問い合わせかは未確認でしたので、担当者も別のメールを受信しました。",
            1,
        ),
        (
            "届いていましたが、私も同じ問い合わせかは未確認でしたので、例文「わたくしが同じ問い合わせだと確認しました」を読みました。",
            1,
        ),
        (
            "届いていましたが、私も同じ問い合わせだとは確認できませんでした。次はどなたに送ればよいでしょうか？",
            1,
        ),
    ] {
        let text = format!("{start}{outcome}");
        let findings = analyze(&text).unwrap().findings;
        let opening = "追加の対応がありました。";
        let locations: Vec<_> = findings
            .iter()
            .filter(|finding| finding.rule == "reader.result_location")
            .map(|finding| (finding.start.byte, finding.end.byte))
            .collect();
        assert_eq!(locations.len(), expected, "{text:?}");
        assert!(
            locations.iter().all(|&range| range == (0, opening.len())),
            "{text:?}"
        );
    }
}

#[test]
fn leading_action_reads_the_result_of_an_embedded_receipt_check() {
    let opening = "追加の対応がありました。";
    let request = "申込書を確認してもらえますか？";
    let receipt = "という問い合わせがあったかを調べたところ、";
    for (rest, expected) in [
        (format!("{request}{receipt}届いていました。"), 0),
        (format!("「{request}」{receipt}届いていました。"), 0),
        (format!("{request}{receipt}まだ分かりませんでした。"), 1),
        (format!("{request}{receipt}メールが届いていました。"), 1),
        (format!("{request}{receipt}届いていた場合は転送します。"), 1),
        (
            format!("{request}{receipt}届いていましたが、同じ問い合わせかはまだ分かりません。"),
            1,
        ),
        (
            format!("{request}その問い合わせがあったかを調べたところ、届いていました。"),
            1,
        ),
        (
            format!("{request}{receipt}まだ分かりませんでした。翌日届いたことを確認しました。"),
            1,
        ),
        (
            format!("{request}という問い合わせがあったら、転送します。"),
            1,
        ),
        (
            format!(
                "{request}という問い合わせが届いていたかどうかを確かめた結果、確かに届いていました。"
            ),
            0,
        ),
    ] {
        let text = format!("{opening}{rest}");
        let findings = analyze(&text).unwrap().findings;
        let locations: Vec<_> = findings
            .iter()
            .filter(|finding| finding.rule == "reader.result_location")
            .map(|finding| (finding.start.byte, finding.end.byte))
            .collect();
        assert_eq!(locations, vec![(0, opening.len()); expected], "{text:?}");
    }
}

#[test]
fn leading_action_checks_receipt_result_with_and_without_a_topic() {
    let opening = "追加の対応がありました。";
    let check = "確認してもらえますか？という問い合わせが来たか調べたところ、";
    for prefix in [
        "その問い合わせは実際に",
        "実際にその問い合わせは",
        "その問い合わせは",
        "その問い合わせが、確かに",
        "実際に",
        "",
        "確かに",
    ] {
        for (outcome, expected) in [
            ("届いていました。", 0),
            ("届いていたかはまだ分かりませんでした。", 1),
            ("届いていませんでした。", 1),
            ("届いていた場合は転送します。", 1),
        ] {
            let text = format!("{opening}{check}{prefix}{outcome}");
            let locations: Vec<_> = analyze(&text)
                .unwrap()
                .findings
                .iter()
                .filter(|finding| finding.rule == "reader.result_location")
                .map(|finding| (finding.start.byte, finding.end.byte))
                .collect();
            assert_eq!(locations, vec![(0, opening.len()); expected], "{text:?}");
        }
    }
    for result in [
        "そのメールは実際に届いていました。",
        "実際に別の問い合わせが届いていました。",
    ] {
        let text = format!("{opening}{check}{result}");
        let locations: Vec<_> = analyze(&text)
            .unwrap()
            .findings
            .iter()
            .filter(|finding| finding.rule == "reader.result_location")
            .map(|finding| (finding.start.byte, finding.end.byte))
            .collect();
        assert_eq!(locations, [(0, opening.len())], "{text:?}");
    }
}

#[test]
fn leading_action_reads_review_outcomes_with_or_without_a_comma() {
    let opening = "追加の対応がありました。";
    let check = "確認してもらえますか？という問い合わせが来たか調べたところ、";
    for topic in ["その問い合わせは", ""] {
        for lead in [
            "よく見ると",
            "よく見て",
            "改めて見ると",
            "詳しく確かめて",
            "私も念のためよく見て",
            "確認すると",
            "確認したところ",
            "照合すると",
            "照合した結果",
            "調べると",
            "確かめると",
        ] {
            for comma in ["", "、"] {
                for (outcome, expected) in [
                    ("別件でした。", 1),
                    ("元の問い合わせは届いていませんでした。", 1),
                    ("同じ問い合わせかはまだ分かりません。", 1),
                    ("同じ問い合わせでした。", 0),
                    ("別件だった場合は転送します。", 0),
                    ("別件も届いていました。", 0),
                    ("別の問い合わせも届いていて、それは別件でした。", 0),
                    (
                        "別の問い合わせも届いていて、それは別件でしたが、元の問い合わせは届いていませんでした。",
                        1,
                    ),
                ] {
                    let text = format!(
                        "{opening}{check}{topic}実際に届いていましたが、{lead}{comma}{outcome}"
                    );
                    let locations: Vec<_> = analyze(&text)
                        .unwrap()
                        .findings
                        .iter()
                        .filter(|finding| finding.rule == "reader.result_location")
                        .map(|finding| (finding.start.byte, finding.end.byte))
                        .collect();
                    assert_eq!(locations, vec![(0, opening.len()); expected], "{text:?}");
                }
            }
        }
    }
}

#[test]
fn leading_action_checks_what_an_attributed_receipt_report_asserts() {
    let opening = "追加の対応がありました。";
    let receipt = "確認してもらえますか？という問い合わせが来たか調べたところ、届いていましたが、";
    for pause in ["", "、"] {
        for (outcome, expected) in [
            (
                format!("別件であることが分かった{pause}という報告は誤りでした。"),
                0,
            ),
            (
                format!("別件であることが分かった{pause}という報告がありました。"),
                1,
            ),
            (
                format!("別件であることが分かった{pause}という報告はありました。"),
                1,
            ),
            (
                format!("別件であることが分かった{pause}という報告がありましたので、共有します。"),
                1,
            ),
            (
                format!("別件であることが分かった{pause}という報告が届いた。"),
                1,
            ),
            (
                format!("別件であることが分かった{pause}という報告はありませんでした。"),
                0,
            ),
            (
                format!("別件であることが分かった{pause}という報告がありましたら転送します。"),
                0,
            ),
            (
                format!("別件であることが分かった{pause}という報告があったか確認します。"),
                0,
            ),
            (
                format!(
                    "別の問い合わせも届いていて、それは別件であることが分かった{pause}という報告がありました。"
                ),
                0,
            ),
            (
                format!("別件であることが分かった{pause}という報告が正しければ転送します。"),
                0,
            ),
            (format!("別件であることが分かった{pause}とのことです。"), 1),
            (format!("別件だった{pause}とのことです。"), 1),
            (
                format!("別件であることが分かった{pause}とのことでしたら転送します。"),
                0,
            ),
            (format!("別件だ{pause}ということが分かりました。"), 1),
            (
                format!("別件だ{pause}ということが分かったら転送します。"),
                0,
            ),
            (
                format!("別件だ{pause}ということは確認できませんでした。"),
                0,
            ),
            (
                format!(
                    "別の問い合わせも届いていて、それは別件だ{pause}ということが分かりました。"
                ),
                0,
            ),
            (
                format!(
                    "同じ問い合わせかはまだ分かりませんでしたので、照合して同じ問い合わせだ{pause}ということが分かりました。"
                ),
                0,
            ),
        ] {
            let text = format!("{opening}{receipt}{outcome}");
            let locations: Vec<_> = analyze(&text)
                .unwrap()
                .findings
                .iter()
                .filter(|finding| finding.rule == "reader.result_location")
                .map(|finding| (finding.start.byte, finding.end.byte))
                .collect();
            assert_eq!(locations, vec![(0, opening.len()); expected], "{text:?}");
        }
    }
}

#[test]
fn leading_action_keeps_receipt_evidence_when_an_identity_report_is_retracted() {
    let opening = "追加の対応がありました。";
    let receipt = "確認してもらえますか？という問い合わせが来たか調べたところ、届いていましたが、";
    let assert_report = |text: &str, expected| {
        let locations: Vec<_> = analyze(text)
            .unwrap()
            .findings
            .iter()
            .filter(|finding| finding.rule == "reader.result_location")
            .map(|finding| (finding.start.byte, finding.end.byte))
            .collect();
        assert_eq!(locations, vec![(0, opening.len()); expected], "{text:?}");
    };
    for quote_pause in ["", "、"] {
        let report = format!("別件であることが分かった{quote_pause}という報告がありました");
        for clause_pause in ["", "、"] {
            for (follow_up, expected) in [
                ("その報告は誤りでした。", 0),
                ("この報告が、間違いだった。", 0),
                ("別の報告は誤りでした。", 1),
                ("担当者は席を外していました。", 1),
                ("その報告は誤りではありませんでした。", 1),
                ("その報告は誤りだったら、連絡します。", 1),
                ("その報告が誤りなら連絡します。", 1),
                ("その報告は誤りでした、という訂正は撤回されました。", 1),
                (
                    "その報告は誤りでしたが、元の問い合わせは届いていないことが分かりました。",
                    1,
                ),
                (
                    "その報告は誤りでしたが元の問い合わせは届いていませんでした。",
                    1,
                ),
                ("その報告は誤りでしたが元の問い合わせは届いていました。", 0),
            ] {
                let text = format!("{opening}{receipt}{report}が{clause_pause}{follow_up}");
                assert_report(&text, expected);
            }
        }
        let previous_pending = "同じ問い合わせかはまだ分かりませんでしたので、";
        for identity in ["別件であることが分かった", "同じ問い合わせだと確認した"]
        {
            let text = format!(
                "{opening}{receipt}{previous_pending}{identity}{quote_pause}という報告がありましたが、その報告は誤りでした。"
            );
            assert_report(&text, 1);
        }
        let hearsay = format!(
            "{opening}{receipt}別件であることが分かった{quote_pause}とのことでしたが、その報告は誤りでした。"
        );
        assert_report(&hearsay, 0);
    }
}

#[test]
fn leading_action_checks_report_qualification_and_following_receipt_clauses() {
    let opening = "追加の対応がありました。";
    let question = "確認してもらえますか？という問い合わせが来たか調べたところ、";
    let received = "届いていましたが、";
    let pending = "同じ問い合わせかはまだ分かりませんでしたので、";
    let reported_other = "別件だったという報告がありましたが、";
    let reported_same = "同じ問い合わせだったとのことでしたが、";
    let wrong = "その報告は誤りでした";

    let check = |prefix: &str, clause: &str, expected| {
        let text = format!("{opening}{question}{prefix}{clause}");
        let locations: Vec<_> = analyze(&text)
            .unwrap()
            .findings
            .iter()
            .filter(|finding| finding.rule == "reader.result_location")
            .map(|finding| (finding.start.byte, finding.end.byte))
            .collect();
        assert_eq!(locations, vec![(0, opening.len()); expected], "{text:?}");
    };

    let other = format!("{received}{reported_other}");
    let pending_other = format!("{received}{pending}{reported_other}");
    let pending_same = format!("{received}{pending}{reported_same}");
    for pause in ["", "、"] {
        for tail in ["などということはありません。", "と仮定して照合します。"]
        {
            check(&other, &format!("{wrong}{pause}{tail}"), 1);
        }
        check(
            &pending_same,
            &format!("改めて確認したところ{pause}{wrong}。"),
            1,
        );
        for (prefix, arrival, expected) in [
            (pending_other.as_str(), "届いていました", 0),
            (other.as_str(), "届いていませんでした", 1),
        ] {
            check(
                prefix,
                &format!("{wrong}から{pause}元の問い合わせは{arrival}。"),
                expected,
            );
        }
    }
    for complement in ["ことが分かりました", "と判明しました"] {
        check(
            &pending_other,
            &format!("{wrong}が、元の問い合わせは届いていた{complement}。"),
            0,
        );
        check(
            &other,
            &format!("{wrong}が、元の問い合わせは届いていない{complement}。"),
            1,
        );
        check("", &format!("その問い合わせは届いていた{complement}。"), 0);
    }
    check(&other, "照合したところ、その報告は誤りでした。", 0);
    check(&other, "その報告は撤回されました。", 0);
    check(&other, "別の報告は撤回されました。", 1);
    check(&other, "その報告を撤回したら共有します。", 1);
    check(
        &other,
        &format!("{wrong}、とりあえず関係者に共有しました。"),
        0,
    );
}

#[test]
fn leading_action_distinguishes_confirmed_identity_corrections_from_other_receipts() {
    let opening = "追加の対応がありました。";
    let check = "確認してもらえますか？という問い合わせが来たか調べたところ、";
    for lead in ["確認したところ", "確認したところ、"] {
        for (outcome, expected) in [
            ("別件だと分かりました。", 1),
            ("別件であると分かりました。", 1),
            ("別件であることが分かりました。", 1),
            ("別件だったとのことです。", 1),
            ("別件でしたとのことでした。", 1),
            ("別件だと分かったら転送します。", 0),
            ("別件であることが分かったら転送します。", 0),
            ("別件だったとのことでしたら転送します。", 0),
            ("別件だと確認できませんでした。", 0),
            ("別件であることが確認できませんでした。", 0),
            ("同じ問い合わせだと分かりました。", 0),
            (
                "同じ問い合わせかはまだ分かりませんでしたので、照合して同じ問い合わせであることを確認しました。",
                0,
            ),
            ("同じ問い合わせかはまだ分かりません。", 1),
            ("別の問い合わせも届いていました。", 0),
            (
                "別の問い合わせも届いていて、それは別件だったとのことです。",
                0,
            ),
            (
                "別の問い合わせも届いていて、それは別件であることが分かりました。",
                0,
            ),
            (
                "別の問い合わせも届いていて、それは別件だと分かりましたが、元の問い合わせは届いていませんでした。",
                1,
            ),
        ] {
            let text =
                format!("{opening}{check}その問い合わせは実際に届いていましたが、{lead}{outcome}");
            let locations: Vec<_> = analyze(&text)
                .unwrap()
                .findings
                .iter()
                .filter(|finding| finding.rule == "reader.result_location")
                .map(|finding| (finding.start.byte, finding.end.byte))
                .collect();
            assert_eq!(locations, vec![(0, opening.len()); expected], "{text:?}");
        }
    }
}

#[test]
fn leading_action_keeps_requests_before_a_receipt_accuracy_condition() {
    let request = "夕方までに申込書を確認してもらえますか？";
    for (ending, expected) in [
        ("間違いなければ、こちらから連絡します。", 1),
        ("間違いがなかったらこちらから連絡します。", 1),
        ("支障がなければ、関係者に共有します。", 0),
    ] {
        let text =
            format!("{ADDITIONAL_NOTICE}{request}という問い合わせがあった、ということで{ending}");
        assert_leading_action_count(&text, expected);
    }
}

#[test]
fn leading_action_uses_only_unprotected_sentence_punctuation() {
    let question = "夕方までに申込書を確認してもらえますか？";
    let report = "と担当者からメールが届きました。";
    for (request, expected) in [
        (format!("<q>{question}</q>{report}"), 0),
        (format!("<code>{question}</code>という表記でした。"), 0),
        (format!("「{question}」{report}"), 0),
        (
            format!("夕方までに<code>申込書？</code>の表示を確認してもらえますか？{report}"),
            0,
        ),
        (
            "夕方までに<code>申込書？</code>の表示を確認してもらえますか？担当者からメールが届きました。"
                .into(),
            1,
        ),
        (format!("{question}<code>{report}</code>"), 1),
    ] {
        let text = format!("{ADDITIONAL_NOTICE}{request}");
        assert_leading_action_count(&text, expected);
    }
}

fn assert_leading_action_count(text: &str, expected: usize) {
    assert_eq!(leading_action_count(text), expected, "{text:?}");
}

fn leading_action_count(text: &str) -> usize {
    let result = analyze(text).unwrap();
    let hits: Vec<_> = result
        .findings
        .iter()
        .filter(|finding| finding.rule == "reader.result_location")
        .collect();
    if let Some(hit) = hits.first() {
        assert_eq!(
            &text[hit.start.byte..hit.end.byte],
            ADDITIONAL_NOTICE,
            "{text:?}"
        );
    }
    hits.len()
}

#[test]
fn leading_action_stays_in_the_opening_paragraph() {
    for text in [
        format!("{ADDITIONAL_NOTICE}\n\n{WORK_HOURS_REQUEST}"),
        format!("{ADDITIONAL_NOTICE}\n\n- {WORK_HOURS_REQUEST}"),
        format!("{ADDITIONAL_NOTICE}\n\n## 作業\n\n{WORK_HOURS_REQUEST}"),
        format!(
            "[{WORK_HOURS_REQUEST}](https://example.test)\n\n{ADDITIONAL_NOTICE}{WORK_HOURS_REQUEST}"
        ),
        format!(
            "[{WORK_HOURS_REQUEST}](https://example.test) {ADDITIONAL_NOTICE}{WORK_HOURS_REQUEST}"
        ),
    ] {
        assert!(
            analyze(&text)
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.rule != "reader.result_location"),
            "{text:?}"
        );
    }
}

#[test]
fn parser_feature_counts_have_explicit_units() {
    let result = analyze("猫がいます。\n犬もいます。").unwrap();
    assert_eq!(result.metrics.visible_characters, 12);
    assert_eq!(result.metrics.sentence_lengths, vec![5, 5]);
    assert_eq!(result.metrics.kanji_count, 2);
    assert_eq!(result.metrics.mean_sentence_length, 5.0);
    let blocks = analyze("# 見出し\n\n- **記録**\n- 次の記録").unwrap();
    assert_eq!(blocks.metrics.headings, 1);
    assert_eq!(blocks.metrics.lists, 1);
    assert_eq!(blocks.metrics.strong_spans, 1);
}

#[test]
fn comparisons_never_certify_semantic_equivalence() {
    let result = compare("失敗した場合だけ、3回再送してください。", "5回再送します。").unwrap();
    assert_eq!(result["numeric_fragments_changed"], true);
    assert_eq!(result["listed_marker_counts_changed"], true);
    assert_eq!(result["semantic_equality"], "not_established");
    assert_eq!(result["changed_region"]["original_start"]["byte"], 0);
    let equal = compare("保存しました。", "保存しました。").unwrap();
    assert_eq!(equal["changed"], false);
    assert_eq!(equal["semantic_equality"], "not_established");
    let changed = compare("犬は3匹です。", "犬は5匹です。").unwrap();
    assert_eq!(changed["changed_region"]["original_start"]["column"], 3);
    assert_eq!(changed["changed_region"]["original_end"]["column"], 4);
    assert_eq!(compare("abc猫", "abc").unwrap()["changed"], true);
    assert_eq!(compare("", "猫").unwrap()["changed"], true);
}

#[test]
fn changed_exact_values_and_code_require_review() {
    for (before, after) in [
        ("`store(3)`", "`store(4)`"),
        ("https://example.test/a", "https://example.test/b"),
        ("担当者が承認する。", "承認者が担当する。"),
    ] {
        assert_eq!(compare(before, after).unwrap()["changed"], true);
        assert_eq!(
            compare(before, after).unwrap()["semantic_equality"],
            "not_established"
        );
    }
}

#[test]
fn limits_and_unknown_fields_are_rejected_without_echoing_input() {
    assert!(analyze(&"x".repeat(MAX_TEXT_BYTES + 1)).is_err());
    assert!(dispatch(&json!({"action":"analyze","text":"猫","path":"secret"})).is_err());
    assert!(dispatch(&json!({"action":"features","text":5})).is_err());
    assert!(dispatch(&json!({"action":"plan","text":"猫","context":false})).is_err());
    assert!(
        dispatch(&json!({"action":"unknown-sensitive-string"}))
            .unwrap_err()
            .to_string()
            .contains("未対応")
    );
    assert_eq!(
        dispatch(&json!({"action":"features"})).unwrap()["authorship_detection"],
        false
    );
    assert_eq!(
        plan("不明です。", "追加情報はありません。").unwrap()["performs_rewrite"],
        false
    );
}

#[test]
fn finding_volume_is_bounded_and_declared() {
    let report = analyze(&"既定です。 ".repeat(300)).unwrap();
    assert_eq!(report.findings.len(), 128);
    assert!(report.findings_limited);
}

#[test]
fn a_url_does_not_silence_following_japanese() {
    let text = "詳細はhttps://x.test/aを見てください。既定の設定です。";
    let hit = analyze(text)
        .unwrap()
        .findings
        .into_iter()
        .find(|f| f.rule == "reader.ambiguous_term")
        .unwrap();
    assert_eq!(&text[hit.start.byte..hit.end.byte], "既定");
    assert!(
        analyze("<https://x.test/既定>")
            .unwrap()
            .findings
            .is_empty()
    );
    assert!(
        analyze("[案内](https://x.test/既定)")
            .unwrap()
            .findings
            .is_empty()
    );
}

#[test]
fn numeric_order_units_kanji_signs_and_bounds_are_candidates() {
    for (before, after) in [
        ("3回失敗したら5回再送。", "5回失敗したら3回再送。"),
        ("3日待ちます。", "3時間待ちます。"),
        ("三回です。", "五回です。"),
        ("3回以上です。", "3回以下です。"),
        ("金額は-500円。", "金額は500円。"),
    ] {
        let result = compare(before, after).unwrap();
        assert_eq!(
            result["numeric_fragments_changed"], true,
            "{before} -> {after}"
        );
        assert_eq!(result["semantic_equality"], "not_established");
    }
    let not_covered = compare("3kgです。", "3gです。").unwrap();
    assert_eq!(not_covered["changed"], true);
    assert_eq!(not_covered["numeric_fragments_changed"], false);
    assert!(
        not_covered["comparison_scope"]
            .as_str()
            .unwrap()
            .contains("対象外の数量表現もあります")
    );
}

#[test]
fn a_missing_quote_does_not_hide_other_paragraphs() {
    let report = analyze("「途中の文\n\n既定の保存先です。\n\n引用の終わり。」").unwrap();
    assert!(
        report
            .findings
            .iter()
            .any(|f| f.rule == "reader.ambiguous_term")
    );
}

#[test]
fn review_mismatched_inner_quote_keeps_analysis_outside_the_outer_quote() {
    let text = "「既定『の保存先」通常」既定の保存先です。";
    let ambiguous: Vec<_> = analyze(text)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.rule == "reader.ambiguous_term")
        .collect();
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].start.byte, text.rfind("既定").unwrap());
}

#[test]
fn wrapped_quotes_hide_their_contents_but_not_surrounding_prose() {
    for text in [
        "「既定の保存先です。\n次に確認します。」既定の保存先を案内します。",
        "『既定の保存先です。\r\n次に確認します。』既定の保存先を案内します。",
    ] {
        let report = analyze(text).unwrap();
        let ambiguous: Vec<_> = report
            .findings
            .iter()
            .filter(|f| f.rule == "reader.ambiguous_term")
            .collect();
        assert_eq!(ambiguous.len(), 1);
        assert_eq!(ambiguous[0].start.byte, text.rfind("既定").unwrap());
    }
}

#[test]
fn code_bracket_examples_do_not_hide_the_following_paragraph_text() {
    let text = "開始記号は `「` です。\n既定の保存先です。\n終了記号は `」` です。";
    assert_eq!(
        analyze(text)
            .unwrap()
            .findings
            .iter()
            .filter(|f| f.rule == "reader.ambiguous_term")
            .count(),
        1
    );
}

#[test]
fn status_check_is_prioritized_and_understands_heading_and_wide_colon() {
    let text = format!(
        "# 状態：完了\n\n{}\n\nテストは未完了です。",
        "既定です。 ".repeat(200)
    );
    let result = analyze(&text).unwrap();
    assert!(result.findings_limited);
    assert!(
        result
            .findings
            .iter()
            .any(|f| f.rule == "reader.status_alignment")
    );
}

#[test]
fn protected_islands_do_not_hide_unrelated_work_in_the_same_paragraph() {
    for text in [
        "状態: 完了\n\nテストは未完了です。詳細は https://ci.example/run/1 を参照。",
        "状態: 完了\n\n「確認」は未完了です。",
        "状態: 完了\n\n「既定の確認」はまだ実行していません。",
    ] {
        let report = analyze(text).unwrap();
        let hit = report
            .findings
            .iter()
            .find(|f| f.rule == "reader.status_alignment")
            .unwrap();
        assert!(["未完了", "まだ実行していません"].contains(&&text[hit.start.byte..hit.end.byte]));
        assert!(
            !report
                .findings
                .iter()
                .any(|f| f.rule == "reader.ambiguous_term")
        );
    }
    let lead = analyze("背景として「資料」を説明します。修正は完了しました。").unwrap();
    assert!(
        lead.findings
            .iter()
            .any(|f| f.rule == "reader.result_location")
    );
}

#[test]
fn utf8_bom_is_metadata_but_locations_refer_to_the_original_source() {
    let text = "\u{feff}状態: 完了。\nテストは未完了です。";
    let result = analyze(text).unwrap();
    assert!(
        result
            .findings
            .iter()
            .any(|f| f.rule == "reader.status_alignment")
    );
    let text = "\u{feff}既定の保存先です。";
    let result = analyze(text).unwrap();
    let f = &result.findings[0];
    assert_eq!(f.start.byte, 3);
    assert_eq!(f.start.character, 1);
    assert_eq!(f.start.column, 2);
    assert_eq!(&text[f.start.byte..f.end.byte], "既定");
    assert_eq!(
        result.metrics.visible_characters,
        "既定の保存先です。".chars().count()
    );
    assert!(
        analyze("\u{feff}---\ntitle: 既定\n---\n保存しました。")
            .unwrap()
            .findings
            .is_empty()
    );
    assert_eq!(plan(text, "").unwrap()["original"], text);
}

#[test]
fn a_visual_line_break_does_not_shorten_a_sentence() {
    let joined = analyze("資料を保存し、結果を確認しました。").unwrap();
    for text in [
        "資料を保存し、\n結果を確認しました。",
        "資料を保存し、  \r\n結果を確認しました。",
    ] {
        assert_eq!(
            analyze(text).unwrap().metrics.sentence_lengths,
            joined.metrics.sentence_lengths
        );
    }
    assert_eq!(
        analyze("猫\n\n犬").unwrap().metrics.sentence_lengths,
        vec![1, 1]
    );
}

#[test]
fn leading_action_checks_qualifications_before_applying_receipt_evidence() {
    let opening = ADDITIONAL_NOTICE;
    let message = "資料をご確認ください。というメールが";
    let report = "届いていましたが、別件だとのことですが、";
    for pause in ["", "、", "，", ","] {
        for tail in [
            "とは限りません。",
            "とは言えません。",
            "とすれば再確認します。",
        ] {
            assert_leading_action_count(&format!("{opening}{message}届いた{pause}{tail}"), 1);
            assert_leading_action_count(
                &format!("{opening}{message}{report}その報告は撤回された{pause}{tail}"),
                1,
            );
        }
        assert_leading_action_count(
            &format!("{opening}{message}{report}その報告を撤回した{pause}なんてことはありません。"),
            1,
        );
    }
    for correction in [
        "その報告を取り消しました。",
        "念のため確かめたところ、その報告は誤りでした。",
        "私が照合した結果、この報告は誤りでした。",
    ] {
        assert_leading_action_count(&format!("{opening}{message}{report}{correction}"), 0);
    }
}

#[test]
fn leading_action_reads_later_evidence_for_the_same_message() {
    let opening = ADDITIONAL_NOTICE;
    let message = "資料をご確認ください。というメール";
    let checked = "が先方から来たか調べたところ、元のメールは";
    for observation in ["が届いていました", "を受信しました", "が届いたと判明した"]
    {
        for connector in ["が", "ので", "から"] {
            for pause in ["", "、"] {
                let lead = format!("{opening}{message}{observation}{connector}{pause}");
                for (tail, expected) in [
                    ("念のため照合すると別件でした。", 1),
                    ("元のメールかどうかは未確認です。", 1),
                    ("別のメールは届かなかったと判明しました。", 0),
                    ("担当者に転送しました。", 0),
                ] {
                    assert_leading_action_count(&format!("{lead}{tail}"), expected);
                }
            }
        }
    }

    for (statement, expected) in [
        ("届いていました。", 0),
        ("届いていたことが確認済みなので担当者に転送しました。", 0),
        ("届かなかったと判明しました。", 1),
        (
            "届かなかったと判明しましたが、確認すると元のメールは届いていました。",
            0,
        ),
        (
            "届いていましたが、元のメールは届かなかったと判明しました。",
            1,
        ),
    ] {
        assert_leading_action_count(&format!("{opening}{message}{checked}{statement}"), expected);
    }

    for (consequence, expected) in [
        ("照合したところ、別件でした。", 1),
        ("同じメールかどうかは未確認です。", 1),
        ("該当のメールを共有します。", 0),
    ] {
        assert_leading_action_count(
            &format!("{opening}{message}が届いた、ということで、{consequence}"),
            expected,
        );
    }
}

#[test]
fn leading_action_distinguishes_reported_and_withdrawn_requests_from_current_requests() {
    let opening = concat!(
        "先ほどの案内に、もう一つ対応がありました。",
        "資料をご確認ください。"
    );
    for (tail, expected) in [
        ("という依頼がありました。", 0),
        ("との依頼が先方から届いていました。", 0),
        ("との先方からの依頼は取り消しました。", 0),
        ("という依頼はしていません。", 0),
        ("という依頼が届いたら共有してください。", 1),
        ("という依頼が届きましたが、照合すると別件でした。", 1),
        ("との依頼が届きましたが、元の依頼かは未確認です。", 1),
        ("との依頼が届きましたが、別の依頼は撤回されました。", 0),
        ("この依頼は取り消します。", 0),
        ("私がその依頼を撤回しました。", 0),
        ("この依頼は撤回された、とは言えません。", 1),
        ("この依頼を取り消した、とすれば再確認します。", 1),
        ("先方からの依頼は取り消しました。", 1),
        ("別の依頼は取り消しました。", 1),
        ("メールが届いていました。", 1),
    ] {
        assert_leading_action_count(&format!("{opening}{tail}"), expected);
    }
}

#[test]
fn leading_action_links_a_report_to_its_explicit_withdrawal_in_the_next_sentence() {
    let opening = "先ほどの案内に、もう一つ対応がありました。資料をご確認ください。というメールが届いていましたが、別件だとのことでした。";
    for (tail, expected) in [
        ("その報告を取り消しました。", 0),
        ("念のため確認した結果、この報告は誤りでした。", 0),
        ("その報告は撤回された、とは言えません。", 1),
        ("別の報告を取り消しました。", 1),
        ("担当者に連絡しました。その報告を取り消しました。", 1),
    ] {
        assert_leading_action_count(&format!("{opening}{tail}"), expected);
    }
}

#[test]
fn leading_action_reads_a_concession_as_a_separate_clause() {
    let receipt = "ご確認ください。というメールが届いた";
    let withdrawal = "ご確認ください。この依頼は取り消した";
    for predicate in [receipt, withdrawal] {
        for pause in ["", "、"] {
            for (tail, count) in [
                ("とはいえ対応は済んでいます。", 0),
                ("とはいえ、対応は済んでいます。", 0),
                ("とはいえません。", 1),
                ("とはいえないと思います。", 1),
                ("とは言えません。", 1),
                ("とは言えていません。", 1),
                ("とは断定できません。", 1),
            ] {
                assert_leading_action_count(
                    &format!("{ADDITIONAL_NOTICE}{predicate}{pause}{tail}"),
                    count,
                );
            }
        }
    }
    assert_leading_action_count(
        &format!("{ADDITIONAL_NOTICE}{receipt}、とはいえ元のメールかは未確認です。"),
        1,
    );
    for (tail, count) in [
        ("が、見積書は共有済みです。", 0),
        ("がっているだけです。", 1),
        ("がる人がいます。", 1),
    ] {
        assert_leading_action_count(&format!("{ADDITIONAL_NOTICE}{withdrawal}{tail}"), count);
    }
}

#[test]
fn leading_action_checks_the_object_of_reception_and_later_corrections() {
    let inquiry = "ご確認ください。というメール";
    for (tail, count) in [
        ("を受信しましたが、元のメールを受信したか未確認です。", 1),
        ("を受信しましたが、別のメールを受信したかは未確認です。", 0),
        (
            "が届かなかったと判明しましたが、再確認すると元のメールを受信したことが分かりました。",
            0,
        ),
        (
            "が届いていましたが、元のメールは確かに届きませんでした。",
            1,
        ),
        ("が届いていましたが、別のメールは届きませんでした。", 0),
        (
            "が届きましたが、別のメールも届いたと判明したので、調べるとそれは別件でした。",
            0,
        ),
        (
            "が届きましたが、別のメールも届いたと判明したので、元のメールかは未確認です。",
            1,
        ),
        (
            "が届きましたが、別のメールも届いたとは言えませんから、調べるとそれは別件でした。",
            1,
        ),
    ] {
        assert_leading_action_count(&format!("{ADDITIONAL_NOTICE}{inquiry}{tail}"), count);
    }

    let pending = "見積書を確認していただけますか？という問い合わせが届いたか調べたところ、届いていましたが、同じ問い合わせかは未確認でしたので照合したところ、";
    for (tail, count) in [
        ("元の問い合わせは確かに届いていました。", 0),
        ("元の問い合わせは今朝確かに届いていたと判明しました。", 0),
        ("別の問い合わせは確かに届いていました。", 1),
        ("元の問い合わせは確かに届きませんでした。", 1),
        ("元の問い合わせは確かに届いた、と仮定します。", 1),
    ] {
        assert_leading_action_count(&format!("{ADDITIONAL_NOTICE}{pending}{tail}"), count);
    }
}

#[test]
fn leading_action_requires_a_confirmed_withdrawal_of_the_referenced_request_or_report() {
    for (tail, count) in [
        ("依頼は取り消します。", 0),
        ("この依頼は取り消します。", 0),
        ("別件の依頼は取り消します。", 1),
        ("先方からの依頼は取り消します。", 1),
        ("依頼は取り消していません。", 1),
        ("依頼を取り消した、とすれば共有は不要です。", 1),
        ("この依頼は取り消されたことが分かりました。", 0),
    ] {
        assert_leading_action_count(
            &format!("{ADDITIONAL_NOTICE}見積書をご確認ください。{tail}"),
            count,
        );
    }

    let report = "見積書を確認していただけますか？という問い合わせが届いたか調べたところ、届いていましたが、別件だったという報告がありましたが、";
    for (tail, count) in [
        ("その報告は撤回されたことが分かりました。", 0),
        ("私がその報告を取り消したと確認しました。", 0),
        ("別の報告は撤回されたことが分かりました。", 1),
        ("その報告は撤回されたか確認中です。", 1),
        ("その報告は撤回されたと仮定します。", 1),
        (
            "その報告は撤回されたことが分かりましたが、元の問い合わせかは未確認です。",
            1,
        ),
    ] {
        assert_leading_action_count(&format!("{ADDITIONAL_NOTICE}{report}{tail}"), count);
    }
}

#[test]
fn leading_action_keeps_the_qualification_of_a_reported_request() {
    let request = "見積書を確認していただけますか？";
    for (tail, count) in [
        ("との依頼を受けました。", 0),
        ("との依頼を先方から受けました。", 0),
        ("という依頼はしていない。", 0),
        ("という依頼はしませんでした。", 0),
        ("との依頼を受けた、とは言えません。", 1),
        ("との依頼を受けたと仮定してください。", 1),
        ("との依頼を受けたが、照合すると別件でした。", 1),
        ("との依頼を受けましたが、別の依頼は受けていません。", 0),
    ] {
        assert_leading_action_count(&format!("{ADDITIONAL_NOTICE}{request}{tail}"), count);
    }
}

#[test]
fn leading_action_distinguishes_a_notice_location_from_its_subject() {
    for source in ["下記の", "同封の", "添付の", "別紙に記載の", "送付した"] {
        for title in ["ご案内", "お知らせ", "通知"] {
            let ending = "をご理解のうえ、不明点はご連絡ください。";
            let document = format!("{source}{title}{ending}");
            let event = format!("{source}交通規制の{title}{ending}");
            let procedure = format!("{source}手順の{title}{ending}");
            check_followup_actions(&[(&document, 1), (&event, 0), (&procedure, 1)]);
        }
    }
}

#[test]
fn leading_action_checks_what_a_notice_is_about() {
    for link in ["の", "に関する", "に伴う", "についての"] {
        let event = format!("添付の休業{link}お知らせ");
        let guide = format!("添付の申込手順{link}お知らせ");
        let end = "をご理解いただき、よろしくお願いします。";
        check_followup_actions(&[
            (&format!("{event}{end}"), 0),
            (&format!("{guide}{end}"), 1),
            (
                &format!("{event}をお読みのうえ、不明点はご連絡ください。"),
                1,
            ),
        ]);
    }
}

#[test]
fn leading_action_distinguishes_a_document_reference_from_an_event() {
    for place in ["上記", "以下", "前述", "前記"] {
        let end = "をご理解のうえ、不明点はご連絡ください。";
        for title in ["お知らせ", "ご案内", "ご案内状", "案内文"] {
            let document = format!("{place}の{title}{end}");
            let event = format!("{place}の運休に関する{title}{end}");
            check_followup_actions(&[(&document, 1), (&event, 0)]);
        }
    }
    check_followup_actions(&[
        ("下記の運休をご理解いただき、よろしくお願いします。", 0),
        ("下記のお知らせを読み、今後ともご協力をお願いします。", 1),
        (
            "皆様からいただいた下記のご案内を読み、今後ともご協力をお願いします。",
            0,
        ),
        ("同封の案内文をご理解のうえ、不明点はご連絡ください。", 1),
    ]);
}

#[test]
fn leading_action_keeps_the_sender_when_a_location_follows() {
    for place in ["下記の", "前述の", "前記の"] {
        let item = format!("{place}ご案内");
        let end = "をご理解のうえ、不明点はご連絡ください。";
        let reply = "読み、今後ともご協力をお願いします。";
        check_followup_actions(&[
            (&format!("最新の{item}{end}"), 1),
            (&format!("弊社からの{item}{end}"), 1),
            (&format!("先日お送りした{item}{end}"), 1),
            (&format!("弊社から受け取った{item}{end}"), 1),
            (&format!("受け取った{item}を{reply}"), 0),
            (&format!("皆様からいただいた最新の{item}を{reply}"), 0),
            (&format!("受け取った{item}を各自で{reply}"), 1),
        ]);
    }
}

#[test]
fn leading_action_distinguishes_a_table_from_its_publication() {
    let end = "をご理解のうえ、不明点はご連絡ください。";
    for item in ["料金表", "利用者の一覧", "連絡先の記載"] {
        let text = format!("下記の{item}");
        check_followup_actions(&[
            (&format!("{text}{end}"), 1),
            (&format!("{text}の改定{end}"), 0),
            (&format!("{text}の公表{end}"), 0),
            (&format!("{text}{end}依頼は取り消します。"), 0),
            (&format!("「{text}{end}」と伝えました。"), 0),
        ]);
    }
    check_followup_actions(&[
        (&format!("下記の結果発表{end}"), 0),
        (&format!("下記のZQ-51{end}"), 0),
        ("下記のZQ-51をお読みください。", 1),
    ]);
}

#[test]
fn leading_action_checks_the_subject_of_a_sent_notice() {
    for title in ["お知らせ", "案内", "案内状", "通知書"] {
        let sent = format!("お送りした{title}");
        let event = format!("お送りした休業に関する{title}");
        let received = format!("皆様から受け取った{title}");
        let end = "をご理解のうえ、不明点はご連絡ください。";
        let reply = "読み、今後ともご協力をお願いします。";
        check_followup_actions(&[
            (&format!("{sent}{end}"), 1),
            (&format!("{event}{end}"), 0),
            (&format!("{event}をお読みください。"), 1),
            (&format!("{received}を{reply}"), 0),
            (&format!("{received}を各自で{reply}"), 1),
        ]);
    }
}

#[test]
fn leading_action_checks_the_recipient_of_the_material() {
    let end = "資料を読み、今後ともご協力をお願いします。";
    for (to_reader, from_reader) in [
        ("お手元に届いた", "当社に届いた"),
        ("皆様が受け取った", "皆様から受け取った"),
        ("皆さんに届いた", "皆さんから届いた"),
        ("皆様のお手元に届いた", "先方のお手元に届いた"),
        ("各自が受領した", "受領した"),
    ] {
        check_followup_actions(&[
            (&format!("{to_reader}{end}"), 1),
            (&format!("{from_reader}{end}"), 0),
            (
                &format!("{to_reader}資料を弊社で読み、よろしくお願いします。"),
                0,
            ),
            (
                &format!("{from_reader}資料を各自で読み、よろしくお願いします。"),
                1,
            ),
        ]);
    }
}

#[test]
fn leading_action_distinguishes_the_addressee_from_someone_else() {
    let end = "資料を読み、今後ともご協力をお願いします。";
    for (reader, other) in [
        ("みなさんが受け取った", "みなさんから受け取った"),
        ("お客様が受け取った", "取引先のお客様が受け取った"),
        ("お客さまのご自宅に届いた", "先方のご自宅に届いた"),
        ("ご自宅に届いた", "自宅に届いた"),
    ] {
        check_followup_actions(&[
            (&format!("{reader}{end}"), 1),
            (&format!("{other}{end}"), 0),
        ]);
    }
}

#[test]
fn leading_action_distinguishes_tables_and_documents_from_surfaces() {
    for source in ["下記の", "上記の", "送付した"] {
        let end = "をご理解のうえ、不明点はご連絡ください。";
        for (item, expected) in [
            ("地表", 0),
            ("裏表", 0),
            ("辞表", 1),
            ("辞表の提出", 0),
            ("図表", 1),
            ("図表の公表", 0),
        ] {
            check_followup_actions(&[(&format!("{source}{item}{end}"), expected)]);
        }
    }
}

#[test]
fn leading_action_keeps_the_event_outside_the_document_title() {
    for source in ["添付の", "同封の", "別添の", "送付した"] {
        for (item, event) in [("辞表", "提出"), ("申請書", "受理"), ("図表", "公表")] {
            let text = format!("{source}{item}");
            let end = "をご理解のうえ、不明点はご連絡ください。";
            check_followup_actions(&[
                (&format!("{text}{end}"), 1),
                (&format!("{text}の{event}{end}"), 0),
                (&format!("{text}の{event}手順{end}"), 1),
                (&format!("{text}の{event}についてお読みください。"), 1),
            ]);
        }
    }
}

#[test]
fn leading_action_checks_the_requested_part_of_a_document() {
    let end = "をご理解のうえ、不明点はご連絡ください。";
    for source in ["添付の", "同封の", "下記の", "送付した"] {
        for (item, field, event) in [
            ("見積書", "金額", "提出"),
            ("資料", "要点", "配布"),
            ("資料", "趣旨", "回収"),
            ("規約", "改定箇所", "改定"),
            ("報告書", "第2章の結論", "公表"),
        ] {
            let title = format!("{source}{item}");
            check_followup_actions(&[
                (&format!("{title}の{field}{end}"), 1),
                (&format!("{title}の{event}{end}"), 0),
                (&format!("{title}の{event}方法{end}"), 1),
                (&format!("{title}の{field}の変更{end}"), 0),
            ]);
        }
        check_followup_actions(&[
            (&format!("{source}資料A-3の発売延期{end}"), 0),
            (&format!("{source}資料A-3の延期後の日程{end}"), 1),
        ]);
    }
}

#[test]
fn leading_action_uses_the_referenced_noun_for_short_table_names() {
    let end = "をご理解のうえ、不明点はご連絡ください。";
    for source in ["下記の", "上記の", "送付した", "添付の"] {
        for table in ["帳表", "原表", "次表"] {
            check_followup_actions(&[
                (&format!("{source}{table}{end}"), 1),
                (&format!("{source}{table}の公表{end}"), 0),
            ]);
        }
        for other in ["裏表", "地表", "代表", "業績発表", "総務課"] {
            check_followup_actions(&[(&format!("{source}{other}{end}"), 0)]);
        }
    }
    let read = "も資料を読み、今後ともご協力をお願いします。";
    check_followup_actions(&[
        (&format!("お客様{read}"), 1),
        (&format!("取引先のお客様{read}"), 0),
        (&format!("添付の総務課の原表{end}"), 1),
    ]);
}

#[test]
fn leading_action_distinguishes_a_place_to_check_from_the_team_doing_the_check() {
    for place in [
        "弊社サイト",
        "弊社のサイト",
        "当社ホームページ",
        "当社公式サイト",
        "弊社窓口",
        "弊社店舗",
        "当社アプリ",
        "弊社ポータル",
        "当社の会員ページ",
    ] {
        check_followup_actions(&[
            (
                &format!("{place}で資料をご確認のうえ、不明点はご連絡ください。"),
                1,
            ),
            (
                &format!("{place}にて手順書をご確認のうえ、不明点はご連絡ください。"),
                1,
            ),
            (&format!("{place}で資料を確認し、よろしくお願いします。"), 1),
            (
                &format!("{place}で資料を読み、今後ともご協力をお願いします。"),
                1,
            ),
        ]);
    }
    for actor in ["弊社で", "当社の営業部で", "弊社営業部にて", "弊社の担当が"]
    {
        let check = format!("{actor}資料を確認し、よろしくお願いします。");
        check_followup_actions(&[(&check, 0)]);
    }
    check_followup_actions(&[
        ("弊社サイトで私が資料を確認し、よろしくお願いします。", 0),
        (
            "弊社の担当が当社アプリで通知を確認し、よろしくお願いします。",
            0,
        ),
        (
            "当社アプリで通知をご確認のうえ、不明点はご連絡ください。",
            1,
        ),
        ("弊社窓口で書類を確認し、よろしくお願いします。", 1),
    ]);
}

#[test]
fn leading_action_keeps_designated_forms_as_review_objects() {
    for form in [
        "当社所定の様式",
        "弊社指定の書式",
        "当社の様式",
        "弊社指定の書類",
    ] {
        check_followup_actions(&[
            (&format!("{form}は見直し、よろしくお願いします。"), 1),
            (&format!("{form}は確認し、よろしくお願いします。"), 1),
            (
                &format!("{form}もご確認のうえ、不明点はご連絡ください。"),
                1,
            ),
            (&format!("{form}は弊社で確認し、よろしくお願いします。"), 0),
        ]);
    }
}

#[test]
fn leading_action_checks_who_performs_a_polite_review() {
    for actor in ["私どもで", "私どもが", "当方で", "弊社で"] {
        for verb in ["確認し", "確認しますので", "確認させていただき"] {
            let work = format!("{actor}資料を{verb}");
            check_followup_actions(&[
                (&format!("{work}、よろしくお願いします。"), 0),
                (&format!("{work}、申込書をご提出ください。"), 1),
            ]);
        }
    }
    check_followup_actions(&[
        ("弊社社員が資料を確認し、不明点はご連絡ください。", 0),
        ("当社職員は資料を見直し、よろしくお願いします。", 0),
        (
            "私どもが資料を見直させていただき、よろしくお願いします。",
            0,
        ),
        ("当方にて資料を見直しますので、よろしくお願いします。", 0),
        ("私どもが確認した資料を読み、よろしくお願いします。", 1),
        (
            "当方より届いた資料を読み、今後ともご協力をお願いします。",
            1,
        ),
        (
            "弊社サイトで資料をご確認いただき、よろしくお願いします。",
            1,
        ),
    ]);
}

#[test]
fn leading_action_distinguishes_the_writer_checking_from_a_request_to_check() {
    for actor in ["私が", "弊社の担当が", "弊社営業部の佐藤は", "当社広報室も"]
    {
        for verb in ["読み", "確認し", "見直し"] {
            let work = format!("{actor}資料を{verb}");
            check_followup_actions(&[
                (&format!("{work}、よろしくお願いします。"), 0),
                (&format!("{work}、ご協力をお願いします。"), 0),
                (&format!("{work}、今後ともご協力をお願いします。"), 0),
                (&format!("{work}、回答をお願いします。"), 1),
            ]);
        }
    }
    for verb in ["読み", "確認し", "見直し"] {
        let request = format!("皆さんは資料を{verb}、よろしくお願いします。");
        check_followup_actions(&[(&request, 1)]);
    }
    check_followup_actions(&[
        ("私が資料を確認しました。", 0),
        ("私が確認した資料を読んでください。", 1),
        ("私が確認した資料を見直し、よろしくお願いします。", 1),
        (
            "弊社の担当が見直した資料を確認し、よろしくお願いします。",
            1,
        ),
        (
            "弊社の担当が資料を確認し、各自で手順書を読み、よろしくお願いします。",
            1,
        ),
        (
            "弊社の担当が資料を確認し、皆様は手順書を確認し、よろしくお願いします。",
            1,
        ),
        ("資料を当社広報室の担当が確認し、よろしくお願いします。", 0),
        ("弊社の資料を当社広報室が見直し、よろしくお願いします。", 0),
        (
            "弊社営業部の職員は私が書いた資料を見直し、よろしくお願いします。",
            0,
        ),
        ("私が作成したご案内を見直し、よろしくお願いします。", 1),
        ("ご利用のお客様は資料を見直し、よろしくお願いします。", 1),
    ]);
}

#[test]
fn leading_action_keeps_a_review_request_when_the_writer_only_names_the_material() {
    check_followup_actions(&[
        ("弊社の資料の見直し、よろしくお願いします。", 1),
        ("弊社の資料の確認と見直し、よろしくお願いします。", 1),
        ("私たちの規約の見直し、ご協力をお願いします。", 1),
        ("私が送ったお知らせを確認し、よろしくお願いします。", 1),
        ("私が確認したお知らせを読み、よろしくお願いします。", 1),
        ("当社の資料は各自で見直し、よろしくお願いします。", 1),
        ("当社の通知もご確認のうえ、不明点はご連絡ください。", 1),
        ("私が、資料を確認し、よろしくお願いします。", 0),
        (
            "弊社営業部の職員は、資料を読み、今後ともご協力をお願いします。",
            0,
        ),
        ("当社広報室も、資料を見直し、よろしくお願いします。", 0),
        (
            "弊社の担当が見直した資料も、各自で確認し、よろしくお願いします。",
            1,
        ),
        (
            "私が資料を確認し、お客様はお知らせもご確認のうえ、不明点はご連絡ください。",
            1,
        ),
    ]);
}

#[test]
fn leading_action_keeps_the_subject_across_a_document_topic() {
    let notice = "申込手順に関するお知らせを読み、今後ともよろしくお願いします。";
    check_followup_actions(&[
        (&format!("弊社で添付の{notice}"), 0),
        (&format!("当社営業部の担当が{notice}"), 0),
        (&format!("私が作成した{notice}"), 1),
        (&format!("当社より届いた{notice}"), 1),
        (
            "弊社広報室が改定に伴う資料を見直し、よろしくお願いします。",
            0,
        ),
        (
            "私が書いた規約に関するお知らせを確認し、よろしくお願いします。",
            1,
        ),
    ]);
}

#[test]
fn leading_action_distinguishes_material_owners_and_senders_from_readers() {
    for owner in ["弊社の規約", "私たちのお知らせ", "当社営業部の手順書"] {
        for particle in ["を", "も", "は"] {
            let request = format!("{owner}{particle}ご確認のうえ、不明点はご連絡ください。");
            check_followup_actions(&[(&request, 1)]);
        }
    }
    for sender in ["弊社の担当", "当社営業部の佐藤", "私たち"] {
        for from in ["から", "より"] {
            let request = format!("{sender}{from}届いた資料を読み、今後ともご協力をお願いします。");
            check_followup_actions(&[(&request, 1)]);
        }
    }
    check_followup_actions(&[
        ("弊社の各部署も確認のうえ、不明点はご連絡ください。", 0),
        ("弊社の資料も確認し、よろしくお願いします。", 1),
        ("弊社の規約は見直し、よろしくお願いします。", 1),
        (
            "弊社の担当が確認した資料も見直し、よろしくお願いします。",
            1,
        ),
        (
            "弊社の担当より届いた手順書を確認し、よろしくお願いします。",
            1,
        ),
        (
            "お客様より届いた資料を読み、今後ともご協力をお願いします。",
            0,
        ),
        ("添付の資料の提出を読み、今後ともご協力をお願いします。", 0),
        (
            "添付の資料の提出手順を読み、今後ともご協力をお願いします。",
            1,
        ),
    ]);
}

#[test]
fn leading_action_checks_who_reads_after_a_handover() {
    let end = "資料を読み、今後ともご協力をお願いします。";
    for member in ["弊社の田中", "当社の開発室"] {
        check_followup_actions(&[
            (&format!("{member}は{end}"), 0),
            (&format!("{member}が{end}"), 0),
            (&format!("{member}から届いた{end}"), 1),
            (&format!("{member}がまとめた{end}"), 1),
            (&format!("{member}が説明した書類をお読みください。"), 1),
        ]);
    }
    check_followup_actions(&[
        (&format!("ご利用のお客様は{end}"), 1),
        (&format!("ご利用のお客様が受け取った{end}"), 1),
        (&format!("取引先のお客様が受け取った{end}"), 0),
        ("下記の伝票をご理解のうえ、不明点はご連絡ください。", 1),
        ("下記の意表をご理解のうえ、不明点はご連絡ください。", 0),
        ("下記の投票をご理解のうえ、不明点はご連絡ください。", 0),
    ]);
}

#[test]
fn leading_action_distinguishes_processing_a_document_from_reading_the_result() {
    let end = "をご理解のうえ、不明点はご連絡ください。";
    for source in ["添付の", "下記の", "送付した"] {
        for (event, field) in [
            ("書類の返却", "書類の返却先"),
            ("資料の配布中止", "資料の配布中止に伴う変更箇所"),
            ("申込書の受付終了", "申込書の受付終了日"),
            ("規約の適用開始", "規約の適用開始日"),
            ("規約の見直し", "規約の見直し後の条文"),
            ("見積書の再発行", "見積書の再発行手数料"),
            ("見積書の金額の修正", "見積書の修正後の金額"),
            ("資料の修正", "資料の修正箇所"),
        ] {
            check_followup_actions(&[
                (&format!("{source}{event}{end}"), 0),
                (&format!("{source}{field}{end}"), 1),
            ]);
        }
        check_followup_actions(&[(&format!("{source}資料の修正をお願いします。"), 1)]);
    }
}

#[test]
fn leading_action_keeps_document_names_before_identifiers() {
    let end = "をご理解のうえ、不明点はご連絡ください。";
    for id in ["QT-42", "「G7」"] {
        for kind in ["資料", "文書", "仕様書"] {
            check_followup_actions(&[
                (&format!("{kind}{id}{end}"), 1),
                (&format!("下記の{kind}{id}の変更{end}"), 0),
            ]);
        }
        check_followup_actions(&[
            (&format!("下記の{id}{end}"), 0),
            (&format!("下記の「資料{id}」{end}"), 0),
            (&format!("送付した別表{id}{end}"), 1),
        ]);
    }
    for source in ["下記の", "お送りした"] {
        for item in ["年表", "図表", "別表", "料金表", "一覧"] {
            check_followup_actions(&[
                (&format!("{source}{item}{end}"), 1),
                (&format!("{source}{item}の改定{end}"), 0),
            ]);
        }
        check_followup_actions(&[(&format!("{source}結果発表{end}"), 0)]);
    }
}

#[test]
fn leading_action_distinguishes_sending_information_from_assigning_work() {
    for tail in [
        "先日ご案内した料金改定をご理解いただき、よろしくお願いいたします。",
        "先日ご案内した値上げをご理解いただき、よろしくお願いいたします。",
        "共有した運用の見直しをご理解いただき、よろしくお願いします。",
        "送付した休業のお知らせをご理解いただき、よろしくお願いします。",
        "お送りした値上げのお知らせをご理解いただき、よろしくお願いします。",
        "弊社からのお願いをご理解いただき、ご協力をお願いします。",
        "添付した交通規制の通知をご理解いただき、よろしくお願いします。",
    ] {
        check_followup_actions(&[(tail, 0)]);
    }
    for tail in [
        "共有した運用の手順をご理解いただき、よろしくお願いします。",
        "送付した休業のお知らせをお読みのうえ、ご協力をお願いします。",
        "休業をご理解いただき、申込書の提出にご協力をお願いします。",
        "添付した交通規制の通知をお読みの上、不明点はご連絡ください。",
    ] {
        check_followup_actions(&[(tail, 1)]);
    }
}

#[test]
fn leading_action_checks_the_recipient_before_interpreting_emphasis() {
    for (subject, verb, closing) in [
        ("いただいたご意見", "読み", "ご協力"),
        ("皆様のご意見", "読み", "ご協力"),
        ("お寄せいただいた声", "読んで", "ご支援"),
        ("送ってくれた資料", "読み", "ご協力"),
        ("提出された報告書", "読み", "ご協力"),
        ("ご提出の書類", "読み", "ご協力"),
        ("利用者から受け取った資料", "読み", "ご支援"),
    ] {
        let promise = format!("{subject}は必ず{verb}、今後とも{closing}をお願いします。");
        let report = format!("{subject}を{verb}、今後とも{closing}をお願いします。");
        let request = format!("{subject}を各自で{verb}、今後とも{closing}をお願いします。");
        check_followup_actions(&[(&promise, 0), (&report, 0), (&request, 1)]);
    }
    check_followup_actions(&[
        (
            "皆様は頂いた資料を必ず読み、今後ともご協力をお願いします。",
            1,
        ),
        ("資料は必ず読み、今後ともご協力をお願いします。", 1),
        ("資料は、必ず読み、今後ともご協力をお願いします。", 1),
        (
            "当社から届いた資料は必ず読み、今後ともご協力をお願いします。",
            1,
        ),
        (
            "提出された報告書をお読みいただき、引き続きよろしくお願いします。",
            1,
        ),
        ("頂いた声は必ず読み、別紙に署名してください。", 1),
    ]);
}

#[test]
fn leading_action_preserves_the_topic_of_reading() {
    for (item, expected) in [
        ("はがき", 0),
        ("お送りしたはがき", 1),
        ("いただいたはがき", 0),
        ("お便りはがき", 0),
        ("ご回答の内容", 0),
        ("回答内容", 0),
        ("ご意見の内容", 0),
        ("規約の内容", 1),
        ("共有した回答内容", 1),
        ("ご提出の書類", 0),
        ("弊社が提出した書類", 1),
        ("弊社でも送付した資料", 0),
    ] {
        let text = format!("{item}を読み、今後ともご協力をお願いします。");
        check_followup_actions(&[(&text, expected)]);
    }
}

#[test]
fn leading_action_requires_a_reader_step_before_a_general_sign_off() {
    for object in [
        "アンケートの回答",
        "ご意見",
        "頂いたメール",
        "お便り",
        "レビュー",
        "アンケート結果",
    ] {
        let report = format!("{object}を読み、今後ともご協力をお願いします。");
        let request = format!("{object}をお読みいただき、今後ともご協力をお願いします。");
        check_followup_actions(&[(&report, 0), (&request, 1)]);
    }
    check_followup_actions(&[
        ("コメントを読んで、今後ともご協力をお願いします。", 0),
        (
            "こちらからのコメントを読んで、今後ともご協力をお願いします。",
            1,
        ),
        (
            "皆様からのコメントを読んで、今後ともご協力をお願いします。",
            0,
        ),
        ("必ずコメントを読み、今後ともご協力をお願いします。", 1),
        (
            "先日はコメントを読んでいただき、今後ともよろしくお願いします。",
            0,
        ),
        ("ご感想を読み、今後ともよろしくお願いします。", 0),
        ("頂いた説明書を読み、引き続きご協力をお願いします。", 0),
        ("皆様はご意見を読み、今後ともご協力をお願いします。", 1),
        ("弊社でレビューを読み、今後ともよろしくお願いします。", 0),
        ("各自でレビューを読み、今後ともよろしくお願いします。", 1),
        ("皆様は頂いた感想を読み、今後ともご協力をお願いします。", 1),
        ("頂いた感想を読んで今後ともよろしくお願いします。", 0),
        (
            "ご案内した台本を各自で読み、引き続きよろしくお願いします。",
            1,
        ),
        (
            "弊社がご案内したXJ-83をお読みいただき、今後ともご協力をお願いします。",
            1,
        ),
        (
            "弊社がご案内したXJ-83を弊社で読み、今後ともご協力をお願いします。",
            0,
        ),
        (
            "お送りしたコメントを読んで、今後ともご協力をお願いします。",
            1,
        ),
        ("コメントを読んで、別紙に署名してください。", 1),
        ("ご意見を読んで、改善しました。", 0),
        ("ご意見を読み、資料の確認をよろしくお願いします。", 1),
    ]);
}

#[test]
fn leading_action_distinguishes_instructions_from_notices_about_them() {
    for title in [
        "利用ガイド",
        "ハンドブック",
        "よくある質問",
        "FAQ",
        "注意書き",
        "ヘルプページ",
    ] {
        let request = format!("{title}をご理解のうえ、不明点はご連絡ください。");
        let notice = format!("{title}の変更をご理解のうえ、不明点はご連絡ください。");
        check_followup_actions(&[(&request, 1), (&notice, 0)]);
    }
    for subject in ["プライバシーポリシー", "約款"] {
        let tail = format!("{subject}をご理解のうえ、不明な点はお問い合わせください。");
        check_followup_actions(&[(&tail, 1)]);
    }
    for subject in ["使い方", "仕様", "重要事項説明", "添付した青のしおり"] {
        let tail = format!("{subject}をご理解のうえ、不明点はご連絡ください。");
        check_followup_actions(&[(&tail, 1)]);
    }
    check_followup_actions(&[
        (
            "キャンセルポリシーをご理解いただき、不明点はご連絡ください。",
            1,
        ),
        ("プライバシーポリシーをご理解いただき、ご了承ください。", 1),
        ("キャンセルポリシーをご理解のうえ、ご了承ください。", 1),
        ("利用約款をご理解いただき、ご了承ください。", 1),
        ("ご利用上の注意をご理解のうえ、ご了承ください。", 1),
        ("仕様の変更をご理解のうえ、不明点はご連絡ください。", 0),
        (
            "添付した青のしおりの変更をご理解のうえ、ご了承ください。",
            0,
        ),
        ("別紙に記載の配席メモをご理解いただき、ご了承ください。", 1),
        (
            "配席メモを差し替えたことをご理解いただき、ご了承ください。",
            0,
        ),
        ("結果の公表をご理解いただき、ご了承ください。", 0),
        ("本件の意図をご理解いただき、ご了承ください。", 0),
    ]);
}

#[test]
fn leading_action_checks_who_supplied_the_material_before_a_sign_off() {
    check_followup_actions(&[
        ("いただいた資料を読み、今後ともご協力をお願いします。", 0),
        ("皆様からの書類を読み、今後ともご協力をお願いします。", 0),
        ("こちらからの書類を読み、今後ともご協力をお願いします。", 1),
        ("仕様の解説書を読み、今後ともご協力をお願いします。", 1),
        ("いただいたはがきを読み、今後ともご協力をお願いします。", 0),
        (
            "先方が配布したはがきを読み、今後ともご協力をお願いします。",
            1,
        ),
        ("先方がはがきを読み、今後ともご協力をお願いします。", 0),
        (
            "お送りいただいた台本を読み、引き続きご協力をお願いします。",
            0,
        ),
        ("お送りした台本を読み、引き続きご協力をお願いします。", 1),
        (
            "皆様からの書類をお読みいただき、今後ともご協力をお願いします。",
            1,
        ),
        ("いただいた資料を読み、別紙の記入をお願いします。", 1),
    ]);
}

#[test]
fn leading_action_checks_what_the_reader_is_asked_to_understand() {
    let events = "停電、工事、メンテナンス、値上げ、休業、待ち時間、渋滞、遅れ、仕様の変更";
    for event in events.split('、') {
        check_followup_actions(&[(&format!("{event}をご理解いただき、ご了承ください。"), 0)]);
    }
    check_followup_actions(&[
        (
            "利用規約の内容をよくご理解のうえ、不明な点はお問い合わせください。",
            1,
        ),
        ("注意事項を十分ご理解のうえ、不明点はご連絡ください。", 1),
        ("注意事項を必ずご理解いただき、不明点はご連絡ください。", 1),
        (
            "利用規約もご理解のうえ、不明な点はお問い合わせください。",
            1,
        ),
        ("注意事項はご理解いただき、不明点はご連絡ください。", 1),
        ("内容をよくご理解のうえ、ご了承ください。", 1),
        (
            "資料の内容は、十分にご理解いただき、不明点はご連絡ください。",
            1,
        ),
        (
            "料金の改定は、十分にご理解いただき、よろしくお願いします。",
            0,
        ),
        ("規約の変更もよくご理解のうえ、ご了承ください。", 0),
        ("変更後の規約もよくご理解のうえ、ご了承ください。", 1),
        ("規約を改定したことにご理解いただき、ご了承ください。", 0),
        ("工事をご理解の上不明点があればご連絡ください。", 0),
        ("手順をご理解の上不明点があればご連絡ください。", 1),
        (
            "先方が作った規約もご理解いただき、よろしくお願いします。",
            1,
        ),
        ("当社の規約もご理解のうえ、不明点はご連絡ください。", 1),
        ("先方の各部署も確認のうえ、不明点はご連絡ください。", 0),
        ("先方が規約もご理解いただき、よろしくお願いします。", 0),
        ("先方が規約もご理解いただき、不明点はご連絡ください。", 0),
    ]);
}

#[test]
fn leading_action_separates_reading_feedback_from_asking_for_cooperation() {
    check_followup_actions(&[
        ("皆様のご意見を読んで、今後ともご協力をお願いします。", 0),
        ("皆さんの声を読み、今後ともご協力をお願いします。", 0),
        (
            "いただいた回答はすべて読み、今後ともご協力をお願いします。",
            0,
        ),
        (
            "いただいたご意見の内容を読み、引き続きご協力をお願いします。",
            0,
        ),
        ("ご意見をお読みいただき、今後ともご協力をお願いします。", 1),
        ("利用規約を読み、今後ともご協力をお願いします。", 1),
        ("資料を読んでいただき、今後ともご協力をお願いします。", 1),
        (
            "先日は資料を読んでいただき、今後ともご協力をお願いします。",
            0,
        ),
        (
            "先日の資料を読んでいただき、今後ともご協力をお願いします。",
            1,
        ),
        ("アンケート調査へのご理解とご協力をお願いします。", 1),
        ("アンケート調査の結果へのご理解とご協力をお願いします。", 0),
        ("書類の返送にご理解とご協力をお願いします。", 1),
    ]);
}

#[test]
fn leading_action_distinguishes_reading_and_completed_survey_responses() {
    check_followup_actions(&[
        (
            "ご回答ありがとうございました、今後ともご協力のほどよろしくお願いします。",
            0,
        ),
        (
            "アンケートの結果を共有しました、今後ともご協力をお願いします。",
            0,
        ),
        (
            "先日はアンケートにご回答いただきありがとうございました、引き続きご協力をお願いします。",
            0,
        ),
        ("混雑をご理解いただき、ご了承ください。", 0),
        ("回答いただいた皆様、今後ともご協力をお願いします。", 0),
        ("入力システムの更新にご理解とご協力をお願いします。", 0),
        ("記入済みの方も、引き続きご協力をお願いします。", 0),
        ("ご不便をご理解のうえ、ご了承ください。", 0),
        ("遅延をご理解いただき、不明点はご連絡ください。", 0),
        ("このような事情をご理解いただき、よろしくお願いします。", 0),
        ("何卒ご理解いただき、よろしくお願いします。", 0),
        ("趣旨をご理解いただき、よろしくお願いします。", 0),
        ("経緯をご理解いただき、よろしくお願いします。", 0),
        ("背景をご理解いただき、よろしくお願いします。", 0),
        ("本件をご理解いただき、よろしくお願いします。", 0),
        ("先方が規約を読んでご理解いただきますようお願いします。", 0),
        (
            "アンケート回答済みの方、今後ともご協力のほどお願いいたします。",
            0,
        ),
        ("社内で規約を読んだので、ご了承ください。", 0),
        ("システムの変更をご理解のうえ、ご了承ください。", 0),
        ("利用規約を読んでご理解ください。", 1),
        (
            "利用規約をよく読み、ご理解いただきますようお願いします。",
            1,
        ),
        ("注意事項をお読みのうえ、ご了承ください。", 1),
        ("規約を読み、ご了承ください。", 1),
        (
            "申込条件をよく読んで、ご了承いただきますようお願い申し上げます。",
            1,
        ),
        ("手順をご理解いただき、よろしくお願いします。", 1),
        ("注意事項をご理解のうえ、不明点はご相談ください。", 1),
        ("申込フォームの記入にご理解とご協力をお願いします。", 1),
        ("アンケートへのご理解とご協力をお願いします。", 1),
        (
            "アンケートへのご理解ご協力のほどよろしくお願いいたします。",
            1,
        ),
        ("資料の提出にご理解とご協力をお願いします。", 1),
        ("必要事項の入力へのご理解とご協力をお願いいたします。", 1),
        ("資料の提出にご協力ください。", 1),
        ("変更点をご理解のうえ、不明点はご連絡ください。", 1),
        (
            "個人情報の管理にご配慮のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "ガイドラインをご理解いただき、問題があればご連絡ください。",
            1,
        ),
    ]);
}

#[test]
fn leading_action_preserves_explicit_subjects_of_formal_requests() {
    check_followup_actions(&[
        (
            "利用規約をご理解のうえ、不明な点はお問い合わせください。",
            1,
        ),
        ("注意事項をご理解いただき、不明点はご連絡ください。", 1),
        (
            "利用規約をご承知のうえ、不明な点はお問い合わせください。",
            1,
        ),
        (
            "個人情報の取り扱いに配慮いただき、不明点があればご連絡ください。",
            1,
        ),
        (
            "個人情報の扱いにご配慮のうえ、不明点があればご連絡ください。",
            1,
        ),
        (
            "見積書の作成作業でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "資料の準備作業でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        ("変更点をご承知いただき、問題があればご連絡ください。", 1),
        ("手順をご理解いただき、不明点があればご連絡ください。", 1),
        ("アンケートへのご理解とご協力をお願いいたします。", 1),
        ("資料を見比べたうえで、不備があればご連絡ください。", 1),
        ("近隣にご配慮いただき、問題があればご連絡ください。", 1),
        ("利用条件をご了承のうえ、不明点はご相談ください。", 1),
        (
            "見積書の内容をご理解いただいた上で、問題があればご連絡ください。",
            1,
        ),
        ("ご利用の手引きをご理解のうえ、不明点はご相談ください。", 1),
        (
            "弊社の見積書の準備作業でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "利用規約をお読みいただき、何卒格別のご配慮を賜りますようお願い申し上げます。",
            1,
        ),
        ("利用者への特段のご配慮を賜りますようお願いいたします。", 1),
        (
            "資料の取り扱いに特段のご配慮のほどよろしくお願いいたします。",
            1,
        ),
        ("内容のご確認とご協力をお願いいたします。", 1),
        (
            "個人情報の管理にご配慮くださいますようお願いいたします。",
            1,
        ),
        ("添付資料を確認のうえ、ご理解とご協力をお願いします。", 1),
        ("確認事項をご了承いただき、問題があればご連絡ください。", 1),
        (
            "申込書と添付資料を見比べていただき、問題があればご連絡ください。",
            1,
        ),
        (
            "申込書の記入作業でお手数をおかけしますが、よろしくお願いいたします。",
            1,
        ),
        ("何卒格別のご配慮を賜りますようお願い申し上げます。", 0),
        ("引き続き格別のご配慮を賜りますようお願いいたします。", 0),
        ("特段のご配慮のほどお願い申し上げます。", 0),
        (
            "弊社のデータ入力作業でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "担当者の確認作業でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "先方の準備作業でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "弊社での作成作業でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "弊社の準備作業でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "先方が資料を見比べたうえで、不備があればご連絡ください。",
            0,
        ),
        ("ご事情をご理解のうえ、ご了承ください。", 0),
        ("事情をご理解いただき、ご了承ください。", 0),
        ("事情をご理解いただき、不明点があればご連絡ください。", 0),
        ("何卒ご理解のうえ、ご了承ください。", 0),
        ("今後とも格別のご配慮を賜りますようお願い申し上げます。", 0),
        ("何卒特段のご配慮のほどよろしくお願いいたします。", 0),
        ("当社で資料を確認のうえ、問題があればご連絡ください。", 0),
        (
            "先方が利用規約を理解したうえで、問題があればご連絡ください。",
            0,
        ),
        ("工事へのご理解とご協力をお願いします。", 0),
        ("ご迷惑をおかけしますが、ご理解とご協力をお願いします。", 0),
        (
            "先方で利用条件をご承知のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "担当者が内容を理解したうえで、問題があればご連絡ください。",
            0,
        ),
        (
            "事情をお察しのうえ、ご理解のほどよろしくお願いいたします。",
            0,
        ),
        ("引き続きご協力のほどよろしくお願いします。", 0),
    ]);
}

#[test]
fn leading_action_distinguishes_incidental_work_and_direct_requests() {
    check_followup_actions(&[
        (
            "弊社の資料の確認でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "当社の見積書の確認作業でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "先方の書類の入力作業でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "弊社での確認作業でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "こちら側の修正作業でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "この度の弊社の確認作業でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "弊社で作った保管リストを確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "先方で作成した受領証を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "弊社にて用意した受付表を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "先方で受領した資料を弊社が確認したうえで、不備があればご連絡ください。",
            0,
        ),
        (
            "弊社で預かった書類を確認していただいたうえで、不備があればご連絡ください。",
            1,
        ),
        ("内容を確認していただき、何卒ご理解ください。", 1),
        (
            "ご理解のうえ申込書を記入のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "事情をご理解のうえ内容をご確認いただき、不備があればご連絡ください。",
            1,
        ),
        (
            "資料を確認のうえ、事情もお察しいただき、ご了承ください。",
            1,
        ),
        (
            "ご不便をおかけしますが、ご理解ご協力のほどよろしくお願いします。",
            0,
        ),
        ("ご事情にご配慮のほどよろしくお願いいたします。", 1),
        ("引き続き、申込用紙の記入にご協力ください。", 1),
        ("個人情報の取り扱いにご配慮ください。", 1),
        ("資料の取り扱いにはご配慮をお願いします。", 1),
        ("会場周辺の騒音にご配慮をお願いいたします。", 1),
        ("近隣へのご配慮をお願いいたします。", 1),
        ("個人情報の取り扱いにご配慮のほどお願いします。", 1),
        ("締め切りへのご配慮をお願いします。", 1),
        ("機密保持に、何卒ご配慮のほどよろしくお願いいたします。", 1),
        ("アンケートへのご協力をお願いいたします。", 1),
        ("お客様へのご配慮を賜りますようお願い申し上げます。", 1),
        ("内容をご確認のうえ、ご理解とご協力をお願いします。", 1),
        ("資料に目を通していただき、ご了承ください。", 1),
        ("第2項をご確認いただき、何卒ご容赦ください。", 1),
        (
            "確認作業でご面倒をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "修正作業でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "見積書の入力作業でお手数をおかけしますが、よろしくお願いいたします。",
            1,
        ),
        ("ご配慮ください。", 1),
        ("お申し込みにはご協力をお願いします。", 1),
        ("資料の確認にご協力をお願いいたします。", 1),
        (
            "先方で受け取った資料を確認いただき、問題があればご連絡ください。",
            1,
        ),
        (
            "先方で受け取った資料を確認していただき、問題があればご連絡ください。",
            1,
        ),
        (
            "弊社で届いた書類を確認いただいたうえで、問題があればご連絡ください。",
            1,
        ),
        (
            "先方で受領した資料を確認していただき、問題があればご連絡ください。",
            1,
        ),
        (
            "弊社で預かった資料をお読みいただき、問題があればご連絡ください。",
            1,
        ),
        (
            "当社で作った資料を確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "先方にて保管している書類をご確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "弊社で作成した見積書を確認したうえで、問題があればご連絡ください。",
            1,
        ),
        (
            "先方で受け取った資料を確認くださり、問題があればご連絡ください。",
            1,
        ),
        (
            "弊社で受領した資料を確認してもらったうえで、問題があればご連絡ください。",
            1,
        ),
        (
            "弊社で届いた書類をお確かめのうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "先方が受け取った書類をご確認のうえ、問題があればご連絡ください。",
            1,
        ),
        ("事情をお察しいただき、ご了承ください。", 0),
        ("状況をご賢察いただき、ご容赦ください。", 0),
        ("事情をご理解いただき、ご了承ください。", 0),
        ("事情をご推察のうえ、ご容赦ください。", 0),
        ("事情をお汲み取りいただき、ご理解をお願いいたします。", 0),
        ("事情をご理解のうえ、何卒ご了承ください。", 0),
        ("何卒ご配慮のほどよろしくお願い申し上げます。", 0),
        ("ご配慮を賜りますようお願い申し上げます。", 0),
        ("ご理解ご協力のほどよろしくお願いいたします。", 0),
        ("ご理解とご協力をお願いいたします。", 0),
        ("今後ともご協力のほどお願い申し上げます。", 0),
        ("何卒ご理解、ご協力の程よろしくお願いします。", 0),
        ("ご理解の上、ご了承いただきますようお願いいたします。", 0),
        (
            "メンテナンス作業でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "工事作業でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "復旧作業でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "システム更新作業でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "当社の確認作業でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "当社の入力作業でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "先方の修正作業でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "システムの入替作業でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        ("作業でお手数をおかけしますが、よろしくお願いします。", 0),
        (
            "弊社の移行作業でお手数をおかけしますが、よろしくお願いいたします。",
            0,
        ),
        (
            "先方で受領した資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で預かった資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "先方で保管している資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で到着した資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で受け付けた資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "当社で受け取った資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "先方にて受け取った資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "当社で受信した資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "先方で受理した資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
    ]);
}

#[test]
fn leading_action_keeps_reader_steps_before_formal_closings() {
    check_followup_actions(&[
        ("ご自愛のほどよろしくお願い申し上げます。", 0),
        ("日程調整のご支援をお願い申し上げます。", 1),
        ("機材の準備をご支援くださいますようお願いします。", 1),
        ("日頃のご支援をよろしくお願いいたします。", 0),
        ("資料の確認をお願い申し上げます。", 1),
    ]);
}

fn check_followup_actions(cases: &[(&str, usize)]) {
    let mut mismatches = Vec::new();
    for &(tail, expected) in cases {
        let result = analyze(&format!(
            "{ADDITIONAL_NOTICE}見積書をご確認ください。依頼は取り消します。{tail}"
        ))
        .unwrap();
        let found = result
            .findings
            .iter()
            .filter(|f| f.rule == "reader.result_location")
            .count();
        if found != expected {
            mismatches.push((tail, found));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}

#[test]
fn leading_action_distinguishes_counts_and_courtesies_from_requests() {
    check_followup_actions(&[
        ("移行作業の支援をお願いします。", 1),
        ("資料作成へのご支援をお願いします。", 1),
        ("提出前に日程の確認をお願い申し上げます。", 1),
        ("今後ともご支援をよろしくお願い申し上げます。", 0),
        ("皆様には変わらぬご支援をお願い申し上げます。", 0),
        (
            "ご迷惑をおかけしますが、何卒ご了承いただきますようお願いいたします。",
            0,
        ),
        ("ご理解のほど、何卒よろしくお願いいたします。", 0),
        ("引き続きご愛顧の程、よろしくお願い申し上げます。", 0),
        (
            "弊社で届いた資料を確認し、内容に問題があればご連絡ください。",
            0,
        ),
        (
            "当社が用意した二つの書類を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "担当者に送る二つの資料を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "先方にて見積書を一つ確認したうえで、変更があればご連絡ください。",
            0,
        ),
        (
            "先方で少なくとも一つの資料を確認したうえで、間違いがあればご連絡ください。",
            0,
        ),
        ("先方が作る書類をお読みのうえ、不明点はご連絡ください。", 1),
        ("今後ともご支援賜りますよう、よろしくお願いいたします。", 0),
        ("ご理解を賜りますよう、何卒よろしくお願い申し上げます。", 0),
        (
            "内容をご確認の上、ご理解いただきますようお願い申し上げます。",
            1,
        ),
        (
            "資料を受領した担当者が確認のうえ、不明点はご連絡ください。",
            0,
        ),
        (
            "弊社で多くの書類を早く確認したうえで、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で多くの請求書を確認したうえで、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で一つの資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で二つの見積書を確認したうえで、問題があればご連絡ください。",
            0,
        ),
        (
            "当社で早く資料を確認したうえで、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で二つの資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "先方で受け取った資料を確認したうえで、問題があればご連絡ください。",
            0,
        ),
        (
            "先方で残る書類を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社にて届いた資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で数多くの見積書を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "当社で素早く資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "先方で新しく資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "先方で一つずつ資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "先方で届いた資料を一つずつ確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で二つの資料をご確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で全く別の資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "当社で本日届いた資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社で届いた書類を確認のうえ、追加が必要な場合はご連絡ください。",
            0,
        ),
        (
            "先方で受け取った資料をご確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "弊社で受け取った資料をご確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "当社で作った書類を確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "先方が書く資料を確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "弊社に届いた資料を確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "先方が受け取った資料をご確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "先方で作った二つの資料を確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "先方で作成した二つの資料をご確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "先方に送る資料を確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "弊社で届いた書類をご確認いただき、問題があればご連絡ください。",
            1,
        ),
        ("ご理解のほどよろしくお願い申し上げます。", 0),
        ("ご了承のほどよろしくお願い申し上げます。", 0),
        ("ご容赦のほどよろしくお願い申し上げます。", 0),
        ("ご了承くださいますようお願い申し上げます。", 0),
        ("今後ともご愛顧を賜りますようお願い申し上げます。", 0),
        ("引き続きご支援のほどお願い申し上げます。", 0),
        ("今後ともお引き立てのほどお願い申し上げます。", 0),
        (
            "ご不明な点はお気軽にお問い合わせくださいますようお願い申し上げます。",
            0,
        ),
        ("何卒ご理解のほど、よろしくお願い申し上げます。", 0),
        ("何卒ご理解とご了承の程、よろしくお願い申し上げます。", 0),
        ("今後ともご指導ご鞭撻のほどよろしくお願い申し上げます。", 0),
        ("引き続きご愛顧賜りますようお願い申し上げます。", 0),
        ("ご理解いただきますようお願い申し上げます。", 0),
        ("今後ともどうぞよろしくお願い申し上げます。", 0),
        ("今後ともご愛顧のほどお願いいたします。", 0),
        ("ご自愛ください。", 0),
        (
            "先日はご注文いただき、不明点があればお問い合わせください。",
            0,
        ),
        ("ご負担をおかけしてしまいますが、よろしくお願いします。", 0),
        ("ご配慮のほどよろしくお願いいたします。", 0),
        ("ご了承のほどよろしくお願いいたします。", 0),
        ("ご理解のほどよろしくお願いします。", 0),
        ("ご容赦のほどよろしくお願いいたします。", 0),
        ("ご不明な点があれば、お気軽にお問い合わせください。", 0),
        ("このたびはご注文いただき、必要に応じてご連絡ください。", 0),
        (
            "確認作業でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "資料を確認のうえ、ご了承くださいますようお願い申し上げます。",
            1,
        ),
        ("提出期限のご確認のほどよろしくお願い申し上げます。", 1),
        ("申込書の送付をお願いいたします。", 1),
        ("利用日を記載してくださいますようお願い申し上げます。", 1),
        (
            "申込書を提出のうえ、ご理解のほどよろしくお願い申し上げます。",
            1,
        ),
        (
            "資料をお読みいただき、ご不明な点はお気軽にお問い合わせくださいますようお願い申し上げます。",
            1,
        ),
        ("資料のご確認をお願い申し上げます。", 1),
    ]);
}

#[test]
fn leading_action_separates_who_prepared_the_item_from_who_should_check_it() {
    check_followup_actions(&[
        (
            "先方でまた資料を確認のうえ、不備があればご連絡ください。",
            0,
        ),
        (
            "上司が選ぶ案をご確認のうえ、問題があればご連絡ください。",
            1,
        ),
        (
            "担当者が書く案内をご確認のうえ、間違いがあればご連絡ください。",
            1,
        ),
        (
            "先方が用意する資料を弊社にて確認のうえ、問題があればご連絡ください。",
            0,
        ),
        (
            "弊社が受け取る予定の書類をご覧のうえ、不明点があればご連絡ください。",
            1,
        ),
        (
            "当社でまとめた資料を担当者が確認のうえ不備があればご連絡ください。",
            0,
        ),
        (
            "弊社が選んだ資料をお読みのうえ不明点があればご連絡ください。",
            1,
        ),
        ("まず商品をご注文いただき、問題があればご連絡ください。", 1),
        ("先日ご注文いただき、問題があればご連絡ください。", 0),
        (
            "こちらの都合でお手数をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "システムの不調でご面倒をおかけしますが、よろしくお願いします。",
            0,
        ),
        (
            "突然のお願いで申し訳ございませんが、よろしくお願い申し上げます。",
            0,
        ),
        (
            "資料のご確認でご面倒をおかけしますが、よろしくお願いいたします。",
            1,
        ),
        ("恐れ入りますが、見積書をよろしくお願い申し上げます。", 1),
        ("ご不明な点はお気軽にご相談をお願い申し上げます。", 0),
        ("ご不明な点はお気軽にご連絡をお願いいたします。", 0),
        ("恐縮ではございますが、よろしくお願いします。", 0),
        ("お手数ではございますが、よろしくお願いします。", 0),
        ("ご面倒ではございますが、よろしくお願いします。", 0),
        ("ご多忙とは存じますが、よろしくお願いします。", 0),
        ("お忙しい時期かと存じますが、よろしくお願いします。", 0),
        (
            "ご迷惑をおかけするかと思いますが、よろしくお願いします。",
            0,
        ),
        ("勝手を申しますが、よろしくお願いします。", 0),
        ("急で申し訳ないのですが、よろしくお願いします。", 0),
        ("急なお願いで申し訳ないですが、よろしくお願いします。", 0),
        ("ご多忙中とは存じますが、よろしくお願いします。", 0),
        ("夜分に失礼いたしますが、よろしくお願いします。", 0),
        ("お手数をおかけしておりますが、よろしくお願いします。", 0),
        ("お手数をお掛けしますが、よろしくお願いします。", 0),
        ("お忙しいかと思いますが、よろしくお願いします。", 0),
        (
            "急なお願いで申し訳なく存じますが、よろしくお願いします。",
            0,
        ),
        ("お手数ではございますが、よろしくお願いいたします。", 0),
        ("大変恐縮ではございますが、よろしくお願いいたします。", 0),
        ("恐縮でございますが、よろしくお願いいたします。", 0),
        ("大変申し訳ございませんが、よろしくお願いいたします。", 0),
        (
            "当社で作った資料をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "弊社でまとめた資料をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "弊社で受け取った書類をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "弊社で書いた案内をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "当社で作った見積書をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "上司が書いた報告書を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "上司が選んだ候補を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "先方が作る試作品を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "当社で使う資料を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "同僚が作成している資料を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "担当者が提出する資料を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "担当者が作った新しい資料を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "当社で作った資料を先方が確認のうえ、不備があればご連絡ください。",
            0,
        ),
        (
            "当社で追加資料を確認のうえ、不備があればご連絡ください。",
            0,
        ),
        (
            "当社で新たな資料を確認のうえ、不備があればご連絡ください。",
            0,
        ),
        (
            "先方が至急資料を確認のうえ、不備があればご連絡ください。",
            0,
        ),
        (
            "先方が見積書をこちらで確認のうえ、不備があればご連絡ください。",
            0,
        ),
        ("先方で請求書を確認のうえ、不備があればご連絡ください。", 0),
        ("担当者が回答を確認のうえ、不備があればご連絡ください。", 0),
        (
            "私たちが作った資料を同僚が確認のうえ、不備があればご連絡ください。",
            0,
        ),
        (
            "同僚に資料を見せた後で当社が確認のうえ、不備があればご連絡ください。",
            0,
        ),
        (
            "見積書の確認でお手数をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "資料の修正でご面倒をおかけしますが、よろしくお願いします。",
            1,
        ),
        (
            "お手数ではございますが、資料の確認をよろしくお願いいたします。",
            1,
        ),
        ("ご多忙中とは存じますが、ご対応をよろしくお願いします。", 1),
        ("見積書もご確認をよろしくお願い申し上げます。", 1),
        ("今後ともよろしくお願い申し上げます。", 0),
        ("何卒ご了承をお願い申し上げます。", 0),
        (
            "資料の作成をお願いしたいと思いますが、よろしくお願いします。",
            1,
        ),
        ("先日ご利用いただき、不明点はご連絡ください。", 0),
        ("ご注文いただき、不明点はご連絡ください。", 0),
        ("ご注文内容をご確認いただき、不明点はご連絡ください。", 1),
        (
            "見積書を送りますので、ご確認のうえ不備があればご連絡ください。",
            1,
        ),
        ("先方が確認したうえで問題があればご連絡ください。", 0),
        (
            "ご確認いただいたうえでご不明な点があればご連絡ください。",
            1,
        ),
        ("お忙しいところ恐縮ですが、よろしくお願い申し上げます。", 0),
        ("山田さんが確認のうえ、問題があればご連絡ください。", 0),
        ("山田さんもご確認のうえ、問題があればご連絡ください。", 1),
        (
            "先方でとある資料を確認のうえ、問題があればご連絡ください。",
            0,
        ),
        ("皆様で内容をご確認のうえ、不備があればご連絡ください。", 1),
        (
            "皆様にてご確認いただいたうえで、不備があればご連絡ください。",
            1,
        ),
        ("皆さんで確認のうえ、不備があればご連絡ください。", 1),
        (
            "ご担当者様にてご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        ("お客様側でご確認のうえ、不備があればご連絡ください。", 1),
        ("山田様にご確認いただき、不明点はご連絡ください。", 1),
        ("見積書の件ですが、よろしくお願いします。", 1),
        ("請求書の件ですが、よろしくお願いいたします。", 1),
        ("資料の確認が必要ですが、よろしくお願いします。", 1),
        (
            "見積書の修正をお願いしたいのですが、よろしくお願いします。",
            1,
        ),
        (
            "ご確認いただきたい点がありますが、よろしくお願いします。",
            1,
        ),
        (
            "見積書の確認をお願いしたいのですが、よろしくお願いします。",
            1,
        ),
        ("請求書の再発行の件ですが、よろしくお願いいたします。", 1),
        ("明日の会議で使う資料ですが、よろしくお願いします。", 1),
        (
            "代わりに請求書の修正をお願いできればと思いますが、よろしくお願いします。",
            1,
        ),
        (
            "当社で作成した見積書をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "弊社にて作成した資料をご確認いただき、不明点があればご連絡ください。",
            1,
        ),
        (
            "先方に送っていただいた資料をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "お客様にご記入いただいた申込書を確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "上司が作成した資料をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        (
            "弊社で作成した資料を先方が確認のうえ、不備があればご連絡ください。",
            0,
        ),
        (
            "当社で確認する予定の見積書を先方が確認したうえで、問題があればご連絡ください。",
            0,
        ),
        (
            "先方で見積書を確認したうえで、不備があればご連絡ください。",
            0,
        ),
        ("お客様が確認したうえで、不明点があればご連絡ください。", 0),
        (
            "お忙しいところ申し訳ありませんが、よろしくお願いします。",
            0,
        ),
        ("年末年始もよろしくお願いします。", 0),
        ("来週以降もよろしくお願いします。", 0),
        ("週明けもよろしくお願いします。", 0),
        ("お手数ながら、よろしくお願いします。", 0),
        ("悪いけど、よろしくお願いします。", 0),
        ("いつもご利用いただき、不明点があればご連絡ください。", 0),
        ("平素よりご愛顧いただき、不明点があればご連絡ください。", 0),
        (
            "いつもご利用いただいている資料をご確認のうえ、不明点はご連絡ください。",
            1,
        ),
        (
            "先方に送付いただいた見積書をご確認のうえ、不明点はご連絡ください。",
            1,
        ),
        ("先方でご確認いただき、不明点はご連絡ください。", 0),
        ("ご対応をお願いしたいのですが、よろしくお願いします。", 1),
        ("お忙しいとは存じますが、よろしくお願いいたします。", 0),
        ("暑くなりましたが、よろしくお願いします。", 0),
        ("ご連絡が遅くなりましたが、よろしくお願いします。", 0),
        ("申請が必要になりましたが、よろしくお願いします。", 1),
        (
            "日程が決まりましたが、資料の確認をよろしくお願いします。",
            1,
        ),
        (
            "書類をお送りしましたが、内容の確認をよろしくお願いいたします。",
            1,
        ),
    ]);
}

#[test]
fn leading_action_preserves_the_actor_and_discards_only_the_greeting() {
    let mut failures = Vec::new();
    for (tail, expected) in [
        ("大変お手数ですが、よろしくお願いします。", 0),
        ("お忙しいところ恐縮ですが、よろしくお願いいたします。", 0),
        ("お忙しいところ恐縮ですが、よろしくお願いします。", 0),
        ("お忙しいところすみませんが、よろしくお願いします。", 0),
        ("取り急ぎ、よろしくお願いします。", 0),
        ("今週もよろしくお願いします。", 0),
        ("来週もどうぞよろしくお願いします。", 0),
        ("来週もよろしくお願いします。", 0),
        (
            "ご迷惑をおかけして申し訳ありませんが、よろしくお願いします。",
            0,
        ),
        ("寒くなりましたが、よろしくお願いします。", 0),
        ("チーム一同、よろしくお願いします。", 0),
        (
            "先方に確認していただいたうえで、問題があればご連絡ください。",
            0,
        ),
        ("弊社で内容を確認のうえ、問題があればご連絡ください。", 0),
        ("弊社にて確認した上で、問題があればご連絡ください。", 0),
        ("入金を当社で確認した上で、不備があればご連絡ください。", 0),
        (
            "システムで自動確認したうえで、エラーがあればご連絡ください。",
            0,
        ),
        ("担当者側で確認した上で、問題があればご連絡ください。", 0),
        (
            "先方に送る資料をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        ("弊社の請求書を確認のうえ、不備があればご連絡ください。", 1),
        (
            "見積書をシステムでご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        ("資料をお読みいただき、不明点はご連絡ください。", 1),
        ("今週も見積書の送付をよろしくお願いします。", 1),
        ("来週の予定もよろしくお願いします。", 1),
        ("取り急ぎ、申請内容のチェックをよろしくお願いします。", 1),
        (
            "お忙しいところ恐縮ですが、資料の準備もよろしくお願いします。",
            1,
        ),
        ("大変お手数ですが、集計よろしくお願いします。", 1),
        ("お忙しいところ恐縮ですが、資料を確認してください。", 1),
    ] {
        let result = analyze(&format!(
            "{ADDITIONAL_NOTICE}見積書をご確認ください。依頼は取り消します。{tail}"
        ))
        .unwrap();
        let found = result
            .findings
            .iter()
            .filter(|f| f.rule == "reader.result_location")
            .count();
        if found != expected {
            failures.push((tail, found));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn leading_action_preserves_named_work_before_closings_and_optional_followups() {
    let mut mismatches = Vec::new();
    let intro = "見積書をご確認ください。依頼は取り消します。";
    for (tail, expected) in [
        ("見積書もよろしくお願いします。", 1),
        ("請求書の件、よろしくお願いします。", 1),
        ("資料の準備もよろしくお願いします。", 1),
        ("明日の会議の件もよろしくお願いいたします。", 1),
        ("内容を確認のうえ、不備があればご連絡ください。", 1),
        ("お目通しのうえ、不備があればご連絡ください。", 1),
        ("内容を確認した上で、不備があればご連絡ください。", 1),
        ("先方の資料をご確認のうえ、不備があればご連絡ください。", 1),
        ("担当者が資料を確認のうえ、不備があればご連絡ください。", 0),
        ("担当者の確認のうえ、問題があればご連絡ください。", 0),
        ("資料を確認のうえ、問題があればご連絡ください。", 1),
        ("必要に応じて資料を修正し、ご連絡ください。", 1),
        ("ご不明な点は、お気軽にご連絡ください。", 0),
        ("必要に応じて、窓口までお問い合わせください。", 0),
        ("見積書の確認もよろしくお願いします。", 1),
        ("見積書をご確認いただき、不明点はご連絡ください。", 1),
        ("明日までに資料もよろしくお願いします。", 1),
        ("代わりにレビューよろしくお願いします。", 1),
        ("代わりに資料の共有よろしくお願いします。", 1),
        ("代わりに資料を確認してください、よろしくお願いします。", 1),
        ("代わりに資料を確認のうえ、不備があればご連絡ください。", 1),
        (
            "代わりに資料を確認したうえで、問題があればご連絡ください。",
            1,
        ),
        (
            "代わりに資料をご確認いただいたうえで、問題があればご連絡ください。",
            1,
        ),
        ("本日もどうぞよろしくお願いします。", 0),
        ("それでは、皆さま、引き続きよろしくお願いいたします。", 0),
        ("山田さん、よろしくお願いします。", 0),
        ("皆様、本日もよろしくお願いします。", 0),
        ("山田さん、申請書のチェックをよろしくお願いします。", 1),
        (
            "先方が資料を確認したうえで、不備があればご連絡ください。",
            0,
        ),
        (
            "担当者が内容を確認した上で、必要に応じてご連絡ください。",
            0,
        ),
        ("内容は確認済みです。必要に応じてご連絡ください。", 0),
    ] {
        let result = analyze(&format!("{ADDITIONAL_NOTICE}{intro}{tail}")).unwrap();
        let actual = result
            .findings
            .iter()
            .filter(|f| f.rule == "reader.result_location")
            .count();
        if actual != expected {
            mismatches.push((tail, actual));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
    assert_leading_action_count(
        &format!(
            "{ADDITIONAL_NOTICE}資料をご確認ください。というメールが届きました。見積書の確認もよろしくお願いします。"
        ),
        1,
    );
}

#[test]
fn leading_action_separates_optional_contact_and_closings_from_required_work() {
    let mut mismatches = Vec::new();
    let intro = "見積書をご確認ください。依頼は取り消します。";
    for (tail, expected) in [
        ("では、よろしくお願いいたします。", 0),
        ("それでは、よろしくお願いします。", 0),
        ("本日もよろしくお願いします。", 0),
        ("ご迷惑をおかけしますが、よろしくお願いします。", 0),
        ("皆さま、よろしくお願いします。", 0),
        ("改めてよろしくお願いいたします。", 0),
        ("本年もよろしくお願いいたします。", 0),
        ("ご不明な点はお気軽にお問い合わせください。", 0),
        ("必要に応じてご連絡ください。", 0),
        ("先方の確認のうえ、不備があればご連絡ください。", 0),
        ("先方が確認した上で、不備があればご連絡ください。", 0),
        ("到着のうえ、不足があればご連絡ください。", 0),
        ("担当者のご確認のうえ、不備があればご連絡ください。", 0),
        ("念のため、ご確認のうえ、不備があればご連絡ください。", 1),
        (
            "資料を確認していただいた上で、不備があればご連絡ください。",
            1,
        ),
        ("資料をご確認のうえ、必要に応じてご連絡ください。", 1),
        ("本日中にご連絡ください。", 1),
        ("ご不明な点は一覧にして送ってください。", 1),
        ("代わりに資料の確認を頼みます。", 1),
        ("皆さま、資料のご確認をよろしくお願いいたします。", 1),
        ("それでは、返信のほどよろしくお願いします。", 1),
        ("本日も報告書の作成、よろしくお願いします。", 1),
        ("見積書の確認をどうぞよろしくお願いいたします。", 1),
    ] {
        let result = analyze(&format!("{ADDITIONAL_NOTICE}{intro}{tail}")).unwrap();
        let observed = result
            .findings
            .iter()
            .filter(|f| f.rule == "reader.result_location")
            .count();
        if observed != expected {
            mismatches.push((tail, observed));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:?}");
}

#[test]
fn leading_action_distinguishes_a_sign_off_from_an_action() {
    for prefix in [
        "見積書をご確認ください。依頼は取り消します。",
        "資料をご確認ください。というメールが届きました。",
        "資料をご確認ください。と担当者が言いました。",
    ] {
        for (tail, expected) in [
            ("よろしくお願いします。", 0),
            ("引き続きよろしくお願いいたします。", 0),
            ("お手数ですが、よろしくお願いいたします。", 0),
            ("今後ともよろしくお願い致します。", 0),
            ("以上、よろしくお願いいたします。", 0),
            ("よろしくお願いします！", 0),
            ("以上、何卒よろしくお願いします。", 0),
            ("以上、見積書の確認をよろしくお願いします。", 1),
            ("お手数ですが、資料の確認をお願いします。", 1),
            ("よろしくお願いします。請求書をご確認ください。", 1),
        ] {
            assert_leading_action_count(&format!("{ADDITIONAL_NOTICE}{prefix}{tail}"), expected);
        }
    }
}

#[test]
fn leading_action_recognizes_another_quotation_after_a_receipt() {
    let lead = format!(
        "{ADDITIONAL_NOTICE}資料をご確認ください。というメールが届きました。見積書もご確認ください。"
    );
    for (tail, count) in [
        ("とのことです。", 0),
        ("と先方は書いています。", 0),
        ("と先方が書いていました。", 0),
        ("と先方が言っています。", 0),
        ("と先方から聞いています。", 0),
        ("とのお話でした。", 0),
        ("という依頼も取り消されました。", 0),
        ("という依頼も取り消します。", 0),
        ("という依頼も取り消しません。", 1),
        ("とのことです。別途、納期をお知らせください。", 1),
        ("", 1),
    ] {
        assert_leading_action_count(&format!("{lead}{tail}"), count);
    }
}

#[test]
fn leading_action_keeps_the_unconditional_part_of_a_followup() {
    let lead = format!("{ADDITIONAL_NOTICE}見積書をご確認ください。依頼は取り消します。");
    for (tail, count) in [
        (
            "代わりに資料をご確認のうえ、不備があればご連絡ください。",
            1,
        ),
        ("締切が近い場合でも、資料は本日中にご確認ください。", 1),
        ("どちらの場合も見積書はご確認ください。", 1),
        ("いずれの場合でもご確認ください。", 1),
        ("問題がある場合はご連絡ください。", 0),
        ("代わりに資料を確認してくださいね。", 1),
        ("代わりに資料を確認してほしいです。", 1),
        ("代わりに資料を確認してもらえると助かります。", 1),
        ("資料をご確認いただけますでしょうか？", 1),
        ("資料をご確認いただきました。", 0),
    ] {
        assert_leading_action_count(&format!("{lead}{tail}"), count);
    }
}

#[test]
fn leading_action_checks_new_requests_after_a_report() {
    let opening = format!("{ADDITIONAL_NOTICE}資料をご確認ください。というメールが届きました。");
    for (tail, count) in [
        ("見積書もご確認ください。", 1),
        ("作業時間内に見積書をご確認いただけますか？", 1),
        ("見積書もご確認ください。この依頼は取り消します。", 0),
        ("見積書もご確認ください。と担当者が言いました。", 0),
        ("追加の依頼があった場合はお知らせください。", 0),
        ("ご承知おきください。", 0),
        ("内容は未確認です。", 0),
        ("見積書は確認済みです。", 0),
    ] {
        assert_leading_action_count(&format!("{opening}{tail}"), count);
    }
}

#[test]
fn leading_action_keeps_a_request_left_after_the_withdrawal() {
    let request = "見積書をご確認ください。";
    for subject in ["依頼", "この依頼"] {
        for (tail, count) in [
            (
                "は取り消します。代わりに作業時間内に資料を確認してください。",
                1,
            ),
            ("は取り消しますが、資料はご確認ください。", 1),
            ("は取り消しますので、資料をご確認ください。", 1),
            ("は取り消します。ただし資料の確認はお願いします。", 1),
            (
                "は取り消されたことが分かりました。資料の確認はお願いします。",
                1,
            ),
            ("は取り消します！代わりに資料を確認していただけますか？", 1),
            ("は取り消します。", 0),
            ("は取り消しました。", 0),
            ("は取り消されたことが分かりました。", 0),
        ] {
            assert_leading_action_count(
                &format!("{ADDITIONAL_NOTICE}{request}{subject}{tail}"),
                count,
            );
        }
    }
}

#[test]
fn leading_action_reads_whether_the_later_sentence_leaves_a_task() {
    let request = "見積書をご確認ください。";
    for (tail, count) in [
        ("依頼は取り消しますが、問題があればお知らせください。", 0),
        (
            "依頼は取り消します。追加の依頼があった場合はお知らせください。",
            0,
        ),
        (
            "依頼は取り消します。代わりに資料を確認してください。この依頼は取り消します。",
            0,
        ),
        (
            "依頼は取り消します。代わりに資料を確認してください。と担当者が言いました。",
            0,
        ),
        (
            "依頼は取り消します。代わりに資料を確認してください。この依頼も取り消します。",
            0,
        ),
        (
            "依頼は取り消します。ご不明点がございましたらお知らせください。",
            0,
        ),
        ("依頼は取り消します。資料の確認をお願いしました。", 0),
        ("依頼は取り消します。資料の確認は済みました。", 0),
        ("依頼は取り消します。資料は確認しなくて大丈夫です。", 0),
        ("依頼は取り消しました。ご放念ください。", 0),
        ("依頼は取り消しますので、ご安心ください。", 0),
        ("依頼は取り消します。ご了承のほどお願いいたします。", 0),
        ("依頼は取り消していません。資料も確認してください。", 1),
        ("別件の依頼は取り消します。資料も確認してください。", 1),
    ] {
        assert_leading_action_count(&format!("{ADDITIONAL_NOTICE}{request}{tail}"), count);
    }
}

#[test]
fn leading_action_reads_a_receipt_qualification_in_the_next_sentence() {
    let report = "資料をご確認ください。というメール";
    for (tail, count) in [
        ("が届きましたが、元のメールかは未確認です。", 1),
        ("が届きました。ただし元のメールかは未確認です。", 1),
        ("が届きました。しかし、元のメールかは未確認です。", 1),
        ("が届きました。けれども元のメールかは未確認です。", 1),
        ("が届きました。ところが元のメールかは未確認です。", 1),
        (
            "が届きました。担当に聞きました。上司にも聞きました。ただし元のメールかは未確認です。",
            1,
        ),
        (
            "が届きました。担当に聞きました。ただし元のメールかは未確認です。",
            1,
        ),
        (
            "が届きました。担当に聞きました。ただし別のメールかは未確認です。",
            0,
        ),
        ("が届きました。元のメールかは未確認です。", 1),
        (
            "が届きました。ただし元のメールかは未確認です。代わりに見積書をご確認ください。",
            1,
        ),
        ("が届きました。", 0),
        ("が届きました。元のメールだと確認できました。", 0),
        ("が届きました。なお、元のメールだと確認できました。", 0),
        ("が届きました。ただし返信は不要です。", 0),
        ("が届きました。ただし別のメールかは未確認です。", 0),
        ("が届きました。ただちに共有します。", 0),
        ("は届きませんでしたが、元のメールは届いていました。", 0),
        ("は届きませんでした。ただし元のメールは届いていました。", 0),
        ("は届きませんでした。", 1),
    ] {
        assert_leading_action_count(&format!("{ADDITIONAL_NOTICE}{report}{tail}"), count);
    }
}

#[test]
fn leading_action_leaves_an_opening_request_and_a_completed_report_alone() {
    for text in [
        "見積書をご確認ください。依頼は取り消します。代わりに資料を確認してください。".to_owned(),
        "資料をご確認ください。というメールが届きました。ただし元のメールかは未確認です。".into(),
        format!("{ADDITIONAL_NOTICE}見積書の確認は済みました。依頼は取り消します。"),
        format!("{ADDITIONAL_NOTICE}担当者が確認を終えました。資料の確認はお願いします。"),
    ] {
        assert_leading_action_count(&text, 0);
    }
}

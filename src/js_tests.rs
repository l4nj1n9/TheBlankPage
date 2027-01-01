//! Execute tracked browser JS modules (`static/*.js`) in `boa_engine` and verify
//! they match the Rust server engine exactly, with no Node/npm toolchain required.
//!
//! `boa_engine` is a dev-dependency only; production server binary never links it.

use crate::events::model::{EventEnvelope, EventKind, EventPayload};
use crate::events::state::DocumentState;
use crate::markdown::{counts, map_rendered_to_u16, map_u16_to_rendered, parse_model};
use boa_engine::{Context, Source};
use serde_json::{Value, json};

pub(crate) fn load_ctx(scripts: &[&str]) -> Context {
    let mut ctx = Context::default();
    for path in scripts {
        let code = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        if let Err(e) = ctx.eval(Source::from_bytes(code.as_str())) {
            panic!("failed loading {path} in Boa: {e}");
        }
    }
    ctx
}

pub(crate) fn eval_value(ctx: &mut Context, expr: &str) -> Value {
    let code = format!("JSON.stringify((function(){{ return ({expr}); }})())");
    match ctx.eval(Source::from_bytes(code.as_str())) {
        Ok(v) => {
            let s = v
                .to_string(ctx)
                .map(|s| s.to_std_string_escaped())
                .unwrap_or_else(|_| panic!("non-string result from {expr}"));
            serde_json::from_str(&s).unwrap_or_else(|e| panic!("bad JSON ({e}) from {expr}: {s}"))
        }
        Err(e) => panic!("JS exception in `{expr}`: {e}"),
    }
}

fn env(seq: u64, t_ms: u64, payload: EventPayload) -> EventEnvelope {
    EventEnvelope {
        event_id: format!("ev-{seq}"),
        schema_version: 2,
        seq,
        t_ms,
        client_ts_ms: Some(t_ms),
        client_seq: Some(seq + 1),
        kind: payload.kind(),
        payload,
    }
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

/// Return list of valid UTF-16 boundaries (never inside surrogate pairs).
fn boundaries(text: &str) -> Vec<u64> {
    let mut out = vec![0u64];
    let mut acc = 0u64;
    for c in text.chars() {
        acc += c.len_utf16() as u64;
        out.push(acc);
    }
    out
}

fn state_json(s: &DocumentState) -> Value {
    json!({
        "text": s.text,
        "cursor": s.cursor,
        "selection": s.selection.map(|(a, b)| vec![a, b]),
    })
}

#[test]
fn js_replay_matches_rust_document_state_on_random_and_adversarial_logs() {
    let mut ctx = load_ctx(&["static/replay-engine.js"]);

    // Adversarial hand-built cases: every must-fail payload has Rust and JS failing identically.
    let mut scenarios: Vec<Vec<EventEnvelope>> = Vec::new();
    scenarios.push(vec![
        env(0, 0, EventPayload::EditorStart),
        env(
            1,
            5,
            EventPayload::TextInsert {
                pos: 0,
                text: "A🙂B".into(),
            },
        ),
        env(2, 9, EventPayload::CursorMove { pos: 1 }), // inside surrogate pair!
    ]);
    scenarios.push(vec![
        env(
            0,
            0,
            EventPayload::TextInsert {
                pos: 0,
                text: "hello".into(),
            },
        ),
        env(1, 10, EventPayload::TextDelete { start: 4, end: 2 }), // start > end
    ]);
    scenarios.push(vec![
        env(0, 0, EventPayload::SelectionSet { anchor: 4, head: 0 }), // out of bounds
    ]);
    scenarios.push(vec![
        env(0, 0, EventPayload::EditorStart),
        env(2, 5, EventPayload::EditorEnd), // sequence gap
    ]);
    {
        let mut bad_kind = env(
            0,
            0,
            EventPayload::TextInsert {
                pos: 0,
                text: "x".into(),
            },
        );
        bad_kind.kind = EventKind::TextDelete;
        scenarios.push(vec![bad_kind]);
    }
    scenarios.push(vec![
        env(
            0,
            0,
            EventPayload::TextInsert {
                pos: 0,
                text: "abcdef".into(),
            },
        ),
        env(
            1,
            1,
            EventPayload::HistoryUndo {
                start: Some(1),
                end: Some(4),
                text: Some("XYZ".into()),
                cursor: Some(99), // invalid cursor on new text
            },
        ),
    ]);

    // Seeded random valid + injected-invalid event logs.
    let mut rng = Rng(0xdead_beef_cafe_1234);
    let samples = [
        "a", "b", "é", "🙂", "🚀", " ", "\n", "**", "*", "# ", "- ", "> ", "'", "’", "中文", "\t",
        "❤️",
    ];
    for _ in 0..60 {
        let mut seq_evs: Vec<EventEnvelope> = Vec::new();
        seq_evs.push(env(0, 0, EventPayload::EditorStart));
        let mut doc = DocumentState::new();
        let n = (rng.below(120) + 20) as usize;
        for i in 1..=n {
            let t_ms = doc.text.len() as u64 * 3 + (rng.below(200) as u64) + i as u64 * 7;
            let bnds = boundaries(&doc.text);
            let max_b = bnds[bnds.len() - 1];
            let pick = rng.below(100);
            let payload = match pick {
                0..=24 => {
                    // insert at random valid boundary (or occasionally anywhere valid/invalid)
                    let pos = if rng.below(20) == 0 {
                        rng.below(max_b + 3)
                    } else {
                        bnds[rng.below(bnds.len() as u64) as usize]
                    };
                    let s = samples[rng.below(samples.len() as u64) as usize].to_string();
                    EventPayload::TextInsert { pos, text: s }
                }
                25..=36 => {
                    let a = bnds[rng.below(bnds.len() as u64) as usize];
                    let b = bnds[rng.below(bnds.len() as u64) as usize];
                    let (s, e) = if rng.below(8) == 0 {
                        (b, a)
                    } else {
                        (a.min(b), a.max(b))
                    };
                    EventPayload::TextDelete { start: s, end: e }
                }
                37..=42 => {
                    let a = bnds[rng.below(bnds.len() as u64) as usize];
                    let b = bnds[rng.below(bnds.len() as u64) as usize];
                    let (s, e) = (a.min(b), a.max(b));
                    EventPayload::TextReplace {
                        start: s,
                        end: e,
                        text: samples[rng.below(samples.len() as u64) as usize].to_string(),
                    }
                }
                43..=48 => {
                    let a = bnds[rng.below(bnds.len() as u64) as usize];
                    let b = bnds[rng.below(bnds.len() as u64) as usize];
                    EventPayload::TextPaste {
                        start: a.min(b),
                        end: a.max(b),
                        text: samples[rng.below(samples.len() as u64) as usize].to_string(),
                    }
                }
                49..=62 => {
                    let pos = bnds[rng.below(bnds.len() as u64) as usize];
                    EventPayload::CursorMove { pos }
                }
                63..=75 => {
                    let a = bnds[rng.below(bnds.len() as u64) as usize];
                    let b = bnds[rng.below(bnds.len() as u64) as usize];
                    EventPayload::SelectionSet { anchor: a, head: b }
                }
                76..=80 => EventPayload::SelectionClear,
                81..=87 => {
                    let a = bnds[rng.below(bnds.len() as u64) as usize];
                    let b = bnds[rng.below(bnds.len() as u64) as usize];
                    let (s, e) = (a.min(b), a.max(b));
                    EventPayload::HistoryUndo {
                        start: Some(s),
                        end: Some(e),
                        text: Some("U".into()),
                        cursor: Some(s),
                    }
                }
                88..=92 => {
                    let a = bnds[rng.below(bnds.len() as u64) as usize];
                    let b = bnds[rng.below(bnds.len() as u64) as usize];
                    EventPayload::HistoryRedo {
                        start: Some(a.min(b)),
                        end: Some(a.max(b)),
                        text: None,
                        cursor: None,
                    }
                }
                93..=95 => EventPayload::HistoryUndo {
                    start: None,
                    end: None,
                    text: None,
                    cursor: if rng.below(2) == 0 {
                        Some(bnds[rng.below(bnds.len() as u64) as usize])
                    } else {
                        None
                    },
                },
                96 => EventPayload::EditorStart,
                _ => EventPayload::EditorEnd,
            };
            seq_evs.push(env(i as u64, t_ms, payload));
            // Apply on reference state best-effort so generator keeps producing valid offsets mostly.
            let _ = doc.apply(seq_evs.last().unwrap());
        }
        scenarios.push(seq_evs);
    }

    let all_json = serde_json::to_string(&scenarios).unwrap();
    let js_out = eval_value(
        &mut ctx,
        &format!(
            "(function(){{const logs={all_json};return logs.map(evs=>{{\
                const res={{steps:[], errorIndex:null, errorCode:null}};\
                let st=TbpReplayEngine.initialState();\
                let expected=0;\
                for(let i=0;i<evs.length;i++){{\
                    try {{\
                        if(i===0) expected=evs[0].seq;\
                        if(evs[i].seq!==expected) throw {{code:'InvalidSequence'}};\
                        st=TbpReplayEngine.applyEnvelope(st, evs[i]);\
                        expected+=1;\
                        res.steps.push({{text:st.text,cursor:st.cursor,selection:st.selection}});\
                    }} catch(e) {{ res.errorIndex=i; res.errorCode=e.code||'ERR'; break; }}\
                }}\
                return res;\
            }});}})()"
        ),
    );

    let js_arr = js_out.as_array().unwrap();
    assert_eq!(js_arr.len(), scenarios.len());
    let mut compared_steps = 0usize;
    let mut error_cases = 0usize;
    for (idx, evs) in scenarios.iter().enumerate() {
        let mut doc = DocumentState::new();
        let mut expected_states: Vec<Value> = Vec::new();
        let mut rust_err_idx: Option<usize> = None;
        for (i, ev) in evs.iter().enumerate() {
            let expected_seq = if i == 0 {
                evs[0].seq
            } else {
                evs[i - 1].seq + 1
            };
            let r: Result<(), String> = if ev.seq != expected_seq {
                Err("InvalidSequence".into())
            } else {
                doc.apply(ev).map_err(|e| format!("{e:?}"))
            };
            match r {
                Ok(()) => expected_states.push(state_json(&doc)),
                Err(_) => {
                    rust_err_idx = Some(i);
                    break;
                }
            }
        }
        let js_steps = js_arr[idx]["steps"].as_array().unwrap();
        assert_eq!(
            js_steps.len(),
            expected_states.len(),
            "step count mismatch in scenario {idx}"
        );
        for (a, b) in js_steps.iter().zip(expected_states.iter()) {
            assert_eq!(a, b, "state mismatch in scenario {idx}: js={a} rust={b}");
            compared_steps += 1;
        }
        assert_eq!(
            js_arr[idx]["errorIndex"],
            rust_err_idx.map(|v| json!(v)).unwrap_or(Value::Null),
            "error index mismatch in scenario {idx}"
        );
        if rust_err_idx.is_some() {
            error_cases += 1;
        }
    }
    assert!(
        compared_steps > 1000,
        "expected thorough step coverage, got {compared_steps}"
    );
    assert!(
        error_cases >= 4,
        "expected error scenarios to trigger, got {error_cases}"
    );
}

#[test]
fn js_snapshot_recovery_and_time_seeking_match_rust_replay() {
    let mut ctx = load_ctx(&["static/replay-engine.js"]);
    let mut rng = Rng(42);
    let mut events = Vec::new();
    let mut doc = DocumentState::new();
    doc.apply(&env(0, 0, EventPayload::EditorStart)).unwrap();
    events.push(env(0, 0, EventPayload::EditorStart));
    let mut t = 0u64;
    for seq in 1..200u64 {
        // Include long idle gaps to test timing and snapshot acceleration.
        t += if seq % 37 == 0 {
            30_000
        } else {
            50 + rng.below(500)
        };
        let bnds = boundaries(&doc.text);
        let pos = bnds[rng.below(bnds.len() as u64) as usize];
        let ch = ["a", "b", "é", "🙂", "\n", "*", " "][rng.below(7) as usize];
        let payload = if rng.below(5) == 0 && doc.text.len() > 0 {
            EventPayload::CursorMove { pos }
        } else {
            EventPayload::TextInsert {
                pos,
                text: ch.to_string(),
            }
        };
        let ev = env(seq, t, payload);
        doc.apply(&ev).unwrap();
        events.push(ev);
    }

    // Build snapshots exactly as live.rs does (after applying event at seq S, with its t_ms).
    let mut snapshots = Vec::new();
    for &target_seq in &[0u64, 49, 50, 99, 150] {
        let mut st = DocumentState::new();
        for ev in &events {
            if ev.seq > target_seq {
                break;
            }
            st.apply(ev).unwrap();
        }
        snapshots.push(json!({
            "seq": target_seq,
            "t_ms": events[target_seq as usize].t_ms,
            "text": st.text,
            "cursor": st.cursor,
            "selection": st.selection.map(|(a, b)| vec![a, b]),
        }));
    }

    // Time targets including mid-idle, exact boundaries and past end.
    let last_t = t;
    let time_targets = vec![
        0u64,
        1,
        1000,
        9999,
        20_000,
        45_123,
        last_t / 2,
        last_t - 1,
        last_t,
        last_t + 50_000,
    ];
    let count_targets = vec![0u64, 1, 50, 51, 100, 150, 199, 200, 250];

    let payload = json!({
        "events": events,
        "snapshots": snapshots,
        "times": time_targets,
        "counts": count_targets,
    });
    ctx.eval(Source::from_bytes(
        format!("globalThis.__payload = {};", payload).as_str(),
    ))
    .unwrap();
    let js_res = eval_value(
        &mut ctx,
        "(function(){const p=globalThis.__payload;\
            const byT=p.times.map(t=>TbpReplayEngine.replayFromEvents(p.events,p.snapshots,{tMs:t}));\
            const byC=p.counts.map(c=>TbpReplayEngine.replayFromEvents(p.events,p.snapshots,{count:c}));\
            return {byT, byC};})()",
    );

    for (i, &target_t) in time_targets.iter().enumerate() {
        let mut st = DocumentState::new();
        for ev in &events {
            if ev.t_ms <= target_t {
                st.apply(ev).unwrap();
            }
        }
        assert_eq!(
            js_res["byT"][i],
            state_json(&st),
            "time seek mismatch at t={target_t} (snapshot-assisted)"
        );
    }
    for (i, &cnt) in count_targets.iter().enumerate() {
        let slice = &events[..(cnt as usize).min(events.len())];
        let st = crate::events::state::replay(slice).unwrap();
        assert_eq!(
            js_res["byC"][i],
            state_json(&st),
            "count seek mismatch at count={cnt} (snapshot-assisted)"
        );
    }
}

#[test]
fn js_replay_engine_playback_speed_idle_stop_and_live_ingest() {
    let mut ctx = load_ctx(&["static/replay-engine.js"]);
    let events = vec![
        env(0, 0, EventPayload::EditorStart),
        env(
            1,
            0,
            EventPayload::TextInsert {
                pos: 0,
                text: "A".into(),
            },
        ),
        env(
            2,
            1000,
            EventPayload::TextInsert {
                pos: 1,
                text: "B".into(),
            },
        ),
        // Long 9s idle interval (part of the performance, must be preserved §16).
        env(
            3,
            10_000,
            EventPayload::TextInsert {
                pos: 2,
                text: "C".into(),
            },
        ),
        env(4, 10_000, EventPayload::CursorMove { pos: 0 }), // equal t_ms -> seq order
        env(5, 12_000, EventPayload::EditorEnd),
    ];
    ctx.eval(Source::from_bytes(
        format!(
            "globalThis.__evs = {};",
            serde_json::to_string(&events).unwrap()
        )
        .as_str(),
    ))
    .unwrap();

    // 1) Interval preservation at speed 1 and speed 4 (scaled elapsed time, same relative intervals).
    let mut run = |speed: f64| -> Value {
        eval_value(
            &mut ctx,
            &format!(
                "(function(){{const e=new TbpReplayEngine.ReplayEngine({{events:globalThis.__evs,speed:{speed}}});\
                    const trace=[];\
                    e.play();\
                    for(let i=0;i<40;i++){{ const s=e.tick(250); trace.push([s.positionMs,s.text,s.cursor,s.playing]); if(!s.playing) break; }}\
                    return trace;}})()"
            ),
        )
    };
    let t1 = run(1.0);
    let t4 = run(4.0);
    // At speed 1, after 1000ms wall time positionMs = 1000 -> "AB"; after 4000ms wall -> still "AB" (idle preserved!).
    assert_eq!(
        t1[3][1], "AB",
        "after 1000ms at 1x should have A and B: {t1}"
    );
    assert_eq!(t1[15][1], "AB", "idle interval must not be skipped at 1x");
    assert_eq!(t1[38][1], "AB", "at 9.75s still idle");
    assert_eq!(t1[39][1], "ABC", "at 10.0s C appears");
    // At speed 4, wall time is 4x faster: after 250ms wall (=1000ms replay) -> AB; after 1000ms wall (=4000ms replay) -> still AB.
    assert_eq!(t4[0][1], "AB", "after 250ms wall at 4x (=1s) -> AB: {t4}");
    assert_eq!(
        t4[3][1], "AB",
        "idle interval preserved proportionally at 4x"
    );

    // Precise wall deltas: equal t_ms events ordered by seq (C inserted then cursor moved to 0).
    let detailed = eval_value(
        &mut ctx,
        "(function(){const e=new TbpReplayEngine.ReplayEngine({events:globalThis.__evs});\
            e.play();\
            const s1=e.tick(999).positionMs; const txt1=e.getSnapshot().text;\
            e.tick(1); const txt2=e.getSnapshot().text;\
            e.tick(9000); const afterIdle=e.getSnapshot();\
            e.tick(2000); const end=e.getSnapshot();\
            e.pause(); const p=e.getSnapshot().positionMs; e.tick(5000); const stillPaused=e.getSnapshot().positionMs;\
            e.resume(); return {txt1,txt2,afterIdle,end,p,stillPaused, resumedPos:e.resume()||e.getSnapshot().playing};})()",
    );
    assert_eq!(detailed["txt1"], "A");
    assert_eq!(detailed["txt2"], "AB");
    assert_eq!(detailed["afterIdle"]["text"], "ABC");
    assert_eq!(
        detailed["afterIdle"]["cursor"], 0,
        "cursor_move at equal t_ms applied after insert by seq"
    );
    assert_eq!(detailed["end"]["playing"], false);
    assert_eq!(detailed["end"]["positionMs"], 12_000);
    assert_eq!(detailed["p"], detailed["stillPaused"]);
    assert_eq!(detailed["resumedPos"], true);

    // Stop at selected instant, seek backwards/forwards deterministically, jumpToEvent.
    let ctrl = eval_value(
        &mut ctx,
        "(function(){const e=new TbpReplayEngine.ReplayEngine({events:globalThis.__evs});\
            e.seekToMs(2000); const at2=e.getSnapshot().text;\
            e.stopAtMs(10500); e.play(); e.tick(9000); const atStop=e.getSnapshot();\
            const beforeJump=e.jumpToEvent(3).text;\
            e.seekToMs(500); const back=e.getSnapshot().text;\
            return {at2, stopText:atStop.text, stopPos:atStop.positionMs, stopPlaying:atStop.playing, beforeJump, back};})()",
    );
    assert_eq!(ctrl["at2"], "AB");
    assert_eq!(ctrl["stopText"], "ABC");
    assert_eq!(ctrl["stopPos"], 10_500);
    assert_eq!(ctrl["stopPlaying"], false);
    assert_eq!(ctrl["beforeJump"], "ABC");
    assert_eq!(ctrl["back"], "A");

    // Live ingest: idempotent duplicate delivery ignored, gap throws InvalidSequence.
    let live = eval_value(
        &mut ctx,
        "(function(){\
            const e=new TbpReplayEngine.ReplayEngine({mode:'live'});\
            e.play();\
            const ev0={event_id:'a',schema_version:2,seq:0,t_ms:0,kind:'editor_start',payload:{type:'editor_start'}};\
            const ev1={event_id:'b',schema_version:2,seq:1,t_ms:100,kind:'text_insert',payload:{type:'text_insert',pos:0,text:'x'}};\
            const r0=e.ingestLive(ev0); const r1=e.ingestLive(ev1); const dup=e.ingestLive(ev1);\
            e.tick(50); const followPos=e.getSnapshot().positionMs;\
            let gapCode=null; try { e.ingestLive({event_id:'d',schema_version:2,seq:3,t_ms:200,kind:'editor_end',payload:{type:'editor_end'}}); } catch(err) { gapCode=err.code; }\
            return {r0,r1,dup,text:e.getSnapshot().text,gapCode,followPos};})()",
    );
    assert_eq!(live["r0"], true);
    assert_eq!(live["r1"], true);
    assert_eq!(live["dup"], false);
    assert_eq!(live["text"], "x");
    assert_eq!(live["gapCode"], "InvalidSequence");

    // EventLog format/version validation (§15).
    let fmt = eval_value(
        &mut ctx,
        "(function(){\
            const ok=TbpReplayEngine.validateEventLog({format:'the-blank-page.event-log',version:2,events:[]});\
            let f1=null,f2=null;\
            try{TbpReplayEngine.validateEventLog({format:'other',version:2,events:[]});}catch(e){f1=e.code;}\
            try{TbpReplayEngine.validateEventLog({format:'the-blank-page.event-log',version:1,events:[]});}catch(e){f2=e.code;}\
            return {ok,f1,f2};})()",
    );
    assert_eq!(fmt["ok"], true);
    assert_eq!(fmt["f1"], "UnsupportedFormat");
    assert_eq!(fmt["f2"], "UnsupportedVersion");
}

#[test]
fn js_offset_mapping_matches_rust_and_render_ops_preserve_text() {
    let mut ctx = load_ctx(&["static/markdown.js"]);
    let corpus = [
        "",
        "# Titre **gras**\n\n> une **citation** ici\n- item *un*\n---\n🙂 **é** fin",
        "**a**\n\n\n**b**",
        "# \n- \n> \n1. \n",
        "**complet** puis *italique* et ~~barré~~\n> ligne 2\n> ligne 3",
        "🙂🙂🙂 **🎉**",
    ];
    let inputs = serde_json::to_string(&corpus).unwrap();
    for text in &corpus {
        let model = parse_model(text);
        let plain_u16_len = model.plain_text.encode_utf16().count();
        let init_js = format!(
            "globalThis.__md = {};",
            serde_json::to_string(text).unwrap()
        );
        ctx.eval(Source::from_bytes(init_js.as_str())).unwrap();
        let js_map = eval_value(
            &mut ctx,
            "(function(){const m=TbpMarkdown.parseModel(globalThis.__md);\
                const u2r=[], r2u=[];\
                for(let u=0;u<=m.textLength;u++) u2r.push(TbpMarkdown.mapU16ToRendered(m,u));\
                for(let r=0;r<=m.plainText.length;r++) r2u.push(TbpMarkdown.mapRenderedToU16(m,r));\
                return {u2r,r2u};})()",
        );
        for u in 0..=model.text_length {
            assert_eq!(
                js_map["u2r"][u].as_u64().unwrap() as usize,
                map_u16_to_rendered(&model, u),
                "u->r mismatch at u={u} in {text:?}"
            );
        }
        for r in 0..=plain_u16_len {
            assert_eq!(
                js_map["r2u"][r].as_u64().unwrap() as usize,
                map_rendered_to_u16(&model, r),
                "r->u mismatch at r={r} in {text:?}"
            );
        }
        let _ = inputs;

        // Render ops: cursor appears at most once, selection flags exist for selected text,
        // and concatenating text items reproduces visible text without newlines.
        let ops = eval_value(
            &mut ctx,
            "(function(){return TbpMarkdown.buildRenderOps(globalThis.__md, 4, [0, 12], {showCursor:true});})()",
        );
        let mut texts = String::new();
        let mut cursor_count = 0;
        fn walk(node: &Value, texts: &mut String, cursors: &mut usize) {
            if node["kind"] == "text" {
                texts.push_str(node["text"].as_str().unwrap_or(""));
            } else if node["kind"] == "cursor" {
                *cursors += 1;
            } else if node["kind"] == "br" {
                // <br> renders line break inside p/blockquote
            }
            if let Some(ch) = node["children"].as_array() {
                for c in ch {
                    walk(c, texts, cursors);
                }
            }
            if let Some(items) = node["items"].as_array() {
                for it in items {
                    if let Some(arr) = it.as_array() {
                        for c in arr {
                            walk(c, texts, cursors);
                        }
                    }
                }
            }
        }
        walk(&ops, &mut texts, &mut cursor_count);
        let expected_text: String = model.plain_text.chars().filter(|&c| c != '\n').collect();
        assert_eq!(
            texts, expected_text,
            "render ops must preserve all visible characters"
        );
        assert!(cursor_count <= 1, "cursor marker must never be duplicated");
        let _ = counts(text);
    }
}

fn rust_state_from_json(v: &Value) -> DocumentState {
    let mut st = DocumentState::new();
    st.text = v["text"].as_str().unwrap_or_default().to_string();
    st.cursor = v["cursor"].as_u64().unwrap_or(0);
    st.selection = v["selection"].as_array().and_then(|a| {
        if a.len() == 2 {
            Some((a[0].as_u64().unwrap(), a[1].as_u64().unwrap()))
        } else {
            None
        }
    });
    st
}

fn apply_author_payload(st: &mut DocumentState, seq: &mut u64, pv: &Value) {
    let payload: EventPayload = serde_json::from_value(pv.clone())
        .unwrap_or_else(|e| panic!("payload {pv} failed EventPayload deserialization: {e}"));
    crate::events::format::validate_payload(&payload)
        .unwrap_or_else(|e| panic!("payload {pv} failed server validate_payload: {e}"));
    let ev = env(*seq, *seq * 10, payload);
    *seq += 1;
    st.apply(&ev)
        .unwrap_or_else(|e| panic!("Rust DocumentState::apply failed for {pv}: {e}"));
}

fn assert_trace_matches_rust(steps: &[Value], label: &str) -> DocumentState {
    let mut st = DocumentState::new();
    let mut seq = 0u64;
    for (i, step) in steps.iter().enumerate() {
        for pv in step["events"].as_array().expect("events array") {
            apply_author_payload(&mut st, &mut seq, pv);
        }
        assert_eq!(
            state_json(&st),
            step["state"],
            "{label} step {i} ({}) diverged from Rust DocumentState",
            step["label"]
        );
    }
    st
}

#[test]
fn author_core_gestures_match_rust_state_and_server_validation() {
    let mut ctx = load_ctx(&[
        "static/markdown.js",
        "static/replay-engine.js",
        "static/author-core.js",
    ]);

    // Build deterministic scenario actions in Rust (UTF-16 safe by construction).
    let mut actions: Vec<(String, Value)> = Vec::new();
    for (i, ch) in "The quick brown fox.".chars().enumerate() {
        actions.push((
            format!("ascii-{i}"),
            json!({"type": "type", "text": ch.to_string()}),
        ));
    }
    for (label, t) in [
        ("emoji-1", "🙂"),
        ("emoji-2", "🎉"),
        ("accent", "é"),
        ("combining", "e\u{0301}"),
        ("cjk", "你好"),
        ("nbsp", "\u{00A0}"),
        ("narrow-nbsp", "\u{202F}"),
        ("bom-zwsp", "\u{FEFF}"),
    ] {
        actions.push((label.to_string(), json!({"type": "type", "text": t})));
    }
    actions.push((
        "sel-forward".into(),
        json!({"type": "selection", "anchor": 4, "head": 12}),
    ));
    actions.push((
        "type-over-selection".into(),
        json!({"type": "type", "text": "OK🙂"}),
    ));
    actions.push((
        "sel-backward".into(),
        json!({"type": "selection", "anchor": 15, "head": 5}),
    ));
    actions.push((
        "type-over-backward-selection".into(),
        json!({"type": "type", "text": "🦀"}),
    ));
    actions.push((
        "sel-for-paste".into(),
        json!({"type": "selection", "anchor": 2, "head": 9}),
    ));
    actions.push((
        "paste-over-selection".into(),
        json!({"type": "paste", "text": "Colle\u{00A0}🙂\n"}),
    ));
    actions.push((
        "collapsed-paste".into(),
        json!({"type": "paste", "text": "fin"}),
    ));
    // Backspace immediately after an emoji must delete both UTF-16 code units.
    actions.push((
        "backspace-emoji".into(),
        json!({"type": "delete", "direction": "backward"}),
    ));
    actions.push((
        "delete-forward-emoji".into(),
        json!({"type": "delete", "direction": "forward"}),
    ));
    actions.push((
        "cut-selection".into(),
        json!({"type": "selection", "anchor": 0, "head": 4}),
    ));
    actions.push(("cut".into(), json!({"type": "cut"})));

    // Fuzz additional 160 gestures from valid boundary offsets on a Unicode-rich pool.
    let pool = [
        "a", "é", "🙂", "🎉", "\n", " ", "\u{00A0}", "**", "#", "中", "ß", "🦀", "\u{202F}",
    ];
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    // Generous offset pool (0..64 UTF-16 units): computeGesture clamps to valid,
    // surrogate-safe boundaries in the current document.
    for step in 0..160 {
        let off = |r: &mut Rng| r.below(64) as u64;
        let action = match rng.below(8) {
            0 => {
                let p = pool[rng.below(pool.len() as u64) as usize];
                json!({"type": "type", "text": p})
            }
            1 => {
                let p = pool[rng.below(pool.len() as u64) as usize];
                json!({"type": "paste", "text": p})
            }
            2 => json!({"type": "delete", "direction": "backward"}),
            3 => json!({"type": "delete", "direction": "forward"}),
            4 | 5 => json!({"type": "selection", "anchor": off(&mut rng), "head": off(&mut rng)}),
            6 => json!({"type": "delete", "start": off(&mut rng), "end": off(&mut rng)}),
            _ => json!({"type": "cut"}),
        };
        actions.push((format!("fuzz-{step}"), action));
    }

    let actions_json =
        serde_json::to_string(&actions.iter().map(|(_, a)| a).collect::<Vec<_>>()).unwrap();
    let labels_json =
        serde_json::to_string(&actions.iter().map(|(l, _)| l).collect::<Vec<_>>()).unwrap();

    let out = eval_value(
        &mut ctx,
        &format!(
            r#"(function() {{
                var actions = {actions_json};
                var labels = {labels_json};
                var st = {{ text: '', cursor: 0, selection: null }};
                var steps = [];
                for (var i = 0; i < actions.length; i++) {{
                    var g = TbpAuthorCore.computeGesture(st, actions[i]);
                    st = g.state;
                    steps.push({{ label: labels[i], events: g.events, state: st }});
                }}
                var minCases = [
                    ['🙂', '🎉'], ['a🙂b', 'a🎉b'], ['🙂🎉', '🙂🎊'], ['', '🙂'],
                    ['🙂', ''], ['é', 'è'], ['你好', '你好世界'], ['🙂a🎉', '🙂b🎉']
                ];
                var minDiffs = [];
                for (var m = 0; m < minCases.length; m++) {{
                    var o = minCases[m][0], n = minCases[m][1];
                    var c = TbpAuthorCore.minimalTextChange(o, n);
                    var rebuilt = o.slice(0, c.start) + c.text + o.slice(c.end);
                    var okBounds = TbpAuthorCore.snapBoundaryU16(o, c.start) === c.start &&
                                   TbpAuthorCore.snapBoundaryU16(o, c.end) === c.end &&
                                   TbpAuthorCore.snapBoundaryU16(n, c.start) === c.start &&
                                   TbpAuthorCore.snapBoundaryU16(n, c.start + c.text.length) === c.start + c.text.length;
                    minDiffs.push({{ old: o, new: n, c: c, ok: rebuilt === n && okBounds }});
                }}
                var diffPrevs = [
                    {{ text: 'Hello 🙂 world', cursor: 5, selection: null }},
                    {{ text: 'ab🙂cd🎉ef', cursor: 4, selection: [2, 4] }},
                    {{ text: 'Ligne 1\nLigne 2\u00A0x', cursor: 0, selection: null }}
                ];
                var inputDiffs = [];
                for (var d = 0; d < diffPrevs.length; d++) {{
                    var prev = diffPrevs[d];
                    var plain = TbpMarkdown.parseModel(prev.text).plainText;
                    var variants = [
                        plain.slice(0, 2) + '🎉' + plain.slice(2),
                        plain.slice(0, 1) + plain.slice(4),
                        'X' + plain
                    ];
                    for (var v = 0; v < variants.length; v++) {{
                        var nv = variants[v];
                        var evs = TbpAuthorCore.computeInputDiff(prev, nv, 0, 0, {{ direction: 'forward' }});
                        var endState = TbpAuthorCore.applyPayloads(prev, evs);
                        inputDiffs.push({{ prev: prev, events: evs, expected: endState, label: 'diff-' + d + '-' + v }});
                    }}
                }}
                return {{ steps: steps, minDiffs: minDiffs, inputDiffs: inputDiffs }};
            }})()"#
        ),
    );

    let steps = out["steps"].as_array().unwrap();
    let final_rust = assert_trace_matches_rust(steps, "gesture");

    // Verify specific semantic counts across the first 20 ASCII keystrokes.
    let mut insert_count = 0usize;
    let mut replace_count = 0usize;
    let mut paste_count = 0usize;
    for step in &steps[0..20] {
        for ev in step["events"].as_array().unwrap() {
            match ev["type"].as_str().unwrap() {
                "text_insert" => {
                    insert_count += 1;
                    assert_eq!(
                        ev["text"].as_str().unwrap().chars().count(),
                        1,
                        "each typed character must be one text_insert code point"
                    );
                }
                "text_replace" => replace_count += 1,
                "text_paste" => paste_count += 1,
                _ => {}
            }
        }
    }
    assert_eq!(insert_count, 20, "20 typed chars => 20 text_insert events");
    assert_eq!(replace_count, 0, "typing must never emit text_replace");
    assert_eq!(paste_count, 0, "typing must never emit text_paste");
    assert_eq!(
        steps[19]["state"]["text"].as_str().unwrap(),
        "The quick brown fox."
    );

    let by_label = |l: &str| {
        steps
            .iter()
            .find(|s| s["label"] == l)
            .unwrap_or_else(|| panic!("missing label {l}"))
    };

    // Selection replacement by typing: selection_set -> text_delete -> text_insert.
    let sel_type = &by_label("type-over-selection")["events"];
    let evs = sel_type.as_array().unwrap();
    let pos_of = |t: &str| evs.iter().position(|e| e["type"] == t);
    let sel_i = pos_of("selection_set").expect("selection_set emitted");
    let del_i = pos_of("text_delete").expect("text_delete emitted");
    let ins_i = pos_of("text_insert").expect("text_insert emitted");
    assert!(
        sel_i < del_i && del_i < ins_i,
        "selection_set < delete < insert: {evs:?}"
    );
    assert!(!evs.iter().any(|e| e["type"] == "text_replace"));

    // Paste over selection: one text_paste, zero text_insert, non-empty replaced range.
    let paste_evs = by_label("paste-over-selection")["events"]
        .as_array()
        .unwrap();
    assert_eq!(
        paste_evs
            .iter()
            .filter(|e| e["type"] == "text_paste")
            .count(),
        1
    );
    assert_eq!(
        paste_evs
            .iter()
            .filter(|e| e["type"] == "text_insert")
            .count(),
        0
    );
    let tp = paste_evs
        .iter()
        .find(|e| e["type"] == "text_paste")
        .unwrap();
    assert!(tp["start"].as_u64().unwrap() < tp["end"].as_u64().unwrap());

    // Collapsed paste: single text_paste with start == end.
    let cp_evs = by_label("collapsed-paste")["events"].as_array().unwrap();
    assert_eq!(
        cp_evs.iter().filter(|e| e["type"] == "text_paste").count(),
        1
    );
    let cp = cp_evs.iter().find(|e| e["type"] == "text_paste").unwrap();
    assert_eq!(cp["start"], cp["end"]);

    // Emoji backspace deletes a full surrogate pair (2 UTF-16 units), never 1.
    let emoji_del = eval_value(
        &mut ctx,
        r#"(function() {
            var st = TbpAuthorCore.applyPayloads({text:'',cursor:0,selection:null}, [
                {type:'text_insert', pos:0, text:'a🙂'},
                {type:'cursor_move', pos:3}
            ]);
            var g = TbpAuthorCore.computeGesture(st, {type:'delete', direction:'backward'});
            return g.events;
        })()"#,
    );
    let mut st_e = DocumentState::new();
    st_e.text = "a🙂".into();
    st_e.cursor = 3;
    let mut sq = 1000;
    for pv in emoji_del.as_array().unwrap() {
        apply_author_payload(&mut st_e, &mut sq, pv);
    }
    assert_eq!(st_e.text, "a");
    assert_eq!(st_e.cursor, 1);
    assert_eq!(st_e.selection, None);
    let mut found_emoji_backspace = false;
    for e in emoji_del.as_array().unwrap() {
        if e["type"] == "text_delete" {
            assert_eq!(e["end"].as_u64().unwrap() - e["start"].as_u64().unwrap(), 2);
            found_emoji_backspace = true;
        }
    }
    assert!(found_emoji_backspace);

    // Forward Delete before an emoji also removes both UTF-16 code units.
    let fwd_del = eval_value(
        &mut ctx,
        r#"(function() {
            var st = { text: '🙂z', cursor: 0, selection: null };
            return TbpAuthorCore.computeGesture(st, {type:'delete', direction:'forward'}).events;
        })()"#,
    );
    let mut st_f = DocumentState::new();
    st_f.text = "🙂z".into();
    st_f.cursor = 0;
    let mut sqf = 2000u64;
    for pv in fwd_del.as_array().unwrap() {
        apply_author_payload(&mut st_f, &mut sqf, pv);
    }
    assert_eq!(st_f.text, "z");
    assert_eq!(st_f.cursor, 0);
    assert!(final_rust.cursor <= (final_rust.text.encode_utf16().count() as u64));

    // Minimal diff guarantees (including shared low surrogate 🙂 -> 🎉).
    for md in out["minDiffs"].as_array().unwrap() {
        assert_eq!(md["ok"], json!(true), "minimalTextChange failed for {md}");
    }
    let first_min = &out["minDiffs"][0]["c"];
    assert_eq!(first_min["start"], json!(0));
    assert_eq!(first_min["end"], json!(2));
    assert_eq!(first_min["text"], json!("🎉"));

    // computeInputDiff parity with Rust DocumentState + server validation.
    for d in out["inputDiffs"].as_array().unwrap() {
        let mut st = rust_state_from_json(&d["prev"]);
        let mut seq = 5000u64;
        for pv in d["events"].as_array().unwrap() {
            apply_author_payload(&mut st, &mut seq, pv);
        }
        assert_eq!(
            state_json(&st),
            d["expected"],
            "computeInputDiff parity {}",
            d["label"]
        );
    }
}

#[test]
fn author_core_selection_mapping_markdown_boundaries_and_direction() {
    let mut ctx = load_ctx(&[
        "static/markdown.js",
        "static/replay-engine.js",
        "static/author-core.js",
    ]);

    let out = eval_value(
        &mut ctx,
        r#"(function() {
            var samples = [
                'Plain text only 🙂.',
                '# Heading **bold**\n\nA *em* paragraph with `code` and [link](https://x.y).\n\n> quote line 1\n> quote line 2\n\n- item **one**\n- item deux 🙂\n- third\n\n---\n\nEnd 🎉',
                '**bold** and *em* and ***both*** and --- inside\nline2',
                'a',
                '',
                '🙂🎉🦀'
            ];
            var errors = [];
            var checked = 0;
            function isBound(s, i) {
                return TbpAuthorCore.snapBoundaryU16(s, i) === i;
            }
            for (var s = 0; s < samples.length; s++) {
                var text = samples[s];
                var model = TbpMarkdown.parseModel(text);
                var plain = model.plainText;
                var uBounds = [0, text.length];
                for (var sg = 0; sg < model.segments.length; sg++) {
                    uBounds.push(model.segments[sg].u0, model.segments[sg].u1);
                }
                uBounds = uBounds.filter(function(v, i, arr) {
                    return arr.indexOf(v) === i && isBound(text, v);
                }).sort(function(x, y) { return x - y; });
                // Forward and backward selections across segment boundaries (bounded for Boa).
                var pairs = [];
                var stepI = Math.max(1, Math.floor(uBounds.length / 48));
                var stepJ = Math.max(1, Math.floor(uBounds.length / 24));
                for (var i = 0; i < uBounds.length; i += stepI) {
                    pairs.push([uBounds[i], uBounds[i]]);
                    for (var j = 0; j < uBounds.length; j += stepJ) {
                        if (uBounds[i] !== uBounds[j]) pairs.push([uBounds[i], uBounds[j]]);
                    }
                }
                for (var p = 0; p < pairs.length; p++) {
                    var a = pairs[p][0], h = pairs[p][1];
                    var sel = a === h ? null : [Math.min(a, h), Math.max(a, h)];
                    var cursor = h;
                    var r = TbpAuthorCore.u16SelectionToRendered(model, cursor, sel);
                    if (!(Number.isInteger(r.start) && Number.isInteger(r.end) &&
                          r.start >= 0 && r.end <= plain.length && r.start <= r.end &&
                          isBound(plain, r.start) && isBound(plain, r.end))) {
                        errors.push({kind: 'bad-rendered-bounds', s: s, a: a, h: h, r: r});
                        continue;
                    }
                    var back = TbpAuthorCore.renderedSelectionToU16(text, model, r.start, r.end, r.direction);
                    try {
                        TbpReplayEngine.validateUtf16Offset(text, back.anchor);
                        TbpReplayEngine.validateUtf16Offset(text, back.head);
                    } catch (e) {
                        errors.push({kind: 'canonical-boundary-invalid', s: s, back: back, err: String(e)});
                        continue;
                    }
                    if (back.cursor !== back.head ||
                        (back.selection === null) !== (back.anchor === back.head)) {
                        errors.push({kind: 'anchor-head-cursor-mismatch', s: s, back: back});
                    }
                    if (r.direction === 'backward' && !(back.anchor > back.head)) {
                        errors.push({kind: 'backward-direction-lost', s: s, back: back, r: r});
                    }
                    if (r.direction === 'forward' && !(back.anchor < back.head)) {
                        errors.push({kind: 'forward-direction-lost', s: s, back: back, r: r});
                    }
                    // Fixed point: mapping back to rendered yields identical textarea selection.
                    var r2 = TbpAuthorCore.u16SelectionToRendered(model, back.cursor, back.selection);
                    if (r2.start !== r.start || r2.end !== r.end || r2.direction !== r.direction) {
                        errors.push({kind: 'not-fixed-point', s: s, r1: r, back: back, r2: r2});
                    }
                    checked += 1;
                }
            }
            return { errors: errors.slice(0, 10), errorCount: errors.length, checked: checked };
        })()"#,
    );

    assert!(
        out["checked"].as_u64().unwrap() > 600,
        "expected broad mapping coverage, got {out}"
    );
    assert_eq!(
        out["errorCount"],
        json!(0),
        "selection mapping errors (first 10): {}",
        serde_json::to_string_pretty(&out["errors"]).unwrap()
    );
}

#[test]
fn author_core_undo_redo_parity_and_selection_preserves_redo() {
    let mut ctx = load_ctx(&[
        "static/markdown.js",
        "static/replay-engine.js",
        "static/author-core.js",
    ]);

    let out = eval_value(
        &mut ctx,
        r#"(function() {
            var undo = new TbpAuthorCore.UndoStack(100);
            var st = { text: '', cursor: 0, selection: null };
            var trace = [];
            var recordFlags = [];
            function applyStep(label, events) {
                for (var i = 0; i < events.length; i++) {
                    st = TbpAuthorCore.applyLocal(st, events[i]);
                }
                trace.push({ label: label, events: events, state: st });
            }
            function textGesture(label, action) {
                var before = st;
                var g = TbpAuthorCore.computeGesture(st, action);
                var recorded = undo.record(before, g.state);
                recordFlags.push(recorded);
                applyStep(label, g.events);
            }

            textGesture('type-hello', { type: 'type', text: 'Hello' });
            textGesture('type-emoji', { type: 'type', text: ' 🙂' });
            textGesture('type-world', { type: 'type', text: ' world' });
            textGesture('select', { type: 'selection', anchor: 0, head: 5 });
            // Pure selection movement via computeGesture must not alter undo/redo stacks.
            textGesture('sel-move', { type: 'selection', anchor: 2, head: 8 });
            textGesture('replace-selection', { type: 'type', text: 'Salut 🎉' });
            textGesture('paste-more', { type: 'paste', text: '\n\nSecond **paragraphe**' });

            var flags = [];
            // Undo 4 times.
            for (var u = 0; u < 4; u++) {
                var res = undo.undo(st);
                flags.push({ op: 'undo', nonNull: !!res, cursor: res && res.payload.cursor });
                if (res) applyStep('undo-' + u, [res.payload]);
            }
            // Redo twice.
            for (var r = 0; r < 2; r++) {
                var rres = undo.redo(st);
                flags.push({ op: 'redo', nonNull: !!rres });
                if (rres) applyStep('redo-' + r, [rres.payload]);
            }
            // Undo once more, then perform a pure selection change: redo must survive.
            var u5 = undo.undo(st);
            applyStep('undo-extra', [u5.payload]);
            var selBefore = st;
            var sg = TbpAuthorCore.computeGesture(st, { type: 'selection', anchor: 0, head: 3 });
            var selRecorded = undo.record(selBefore, sg.state);
            applyStep('pure-selection', sg.events);
            var redoAfterSel = undo.redo(st);
            flags.push({ op: 'redo-after-selection', nonNull: !!redoAfterSel, selRecorded: selRecorded });
            if (redoAfterSel) applyStep('redo-after-selection', [redoAfterSel.payload]);

            // A fresh text edit must clear the redo stack.
            textGesture('fresh-edit', { type: 'type', text: '!' });
            var redoAfterEdit = undo.redo(st);
            flags.push({ op: 'redo-after-fresh-edit', nonNull: !!redoAfterEdit });

            return { trace: trace, flags: flags, undoLeft: undo.undoStack.length, redoLeft: undo.redoStack.length };
        })()"#,
    );

    assert_trace_matches_rust(out["trace"].as_array().unwrap(), "undo/redo trace");

    let flags = out["flags"].as_array().unwrap();
    for f in &flags[0..6] {
        assert_eq!(f["nonNull"], json!(true), "unexpected empty undo/redo: {f}");
    }
    assert_eq!(flags[6]["op"], json!("redo-after-selection"));
    assert_eq!(
        flags[6]["nonNull"],
        json!(true),
        "pure selection must not clear redo"
    );
    assert_eq!(
        flags[6]["selRecorded"],
        json!(false),
        "pure selection not pushed onto undo stack"
    );
    assert_eq!(flags[7]["op"], json!("redo-after-fresh-edit"));
    assert_eq!(
        flags[7]["nonNull"],
        json!(false),
        "fresh text edit must clear redo stack"
    );
}

#[test]
fn author_core_gauges_target_counts_and_degraded_health_thresholds() {
    let mut ctx = load_ctx(&[
        "static/markdown.js",
        "static/replay-engine.js",
        "static/author-core.js",
    ]);

    let count_texts = [
        "a\u{00A0}b\u{202F}c\u{FEFF}d\u{2003}e\nf  g",
        "🙂 🙂🎉",
        "  \t\n",
        "",
        "lorem ipsum dolor",
    ];
    let ws_points: Vec<u32> = vec![
        0x09, 0x0a, 0x0d, 0x0e, 0x20, 0x85, 0xa0, 0x1680, 0x2000, 0x200a, 0x200b, 0x2028, 0x2029,
        0x202a, 0x202f, 0x205f, 0x3000, 0xfeff,
    ];
    let texts_json = serde_json::to_string(&count_texts).unwrap();
    let ws_json = serde_json::to_string(&ws_points).unwrap();

    let out = eval_value(
        &mut ctx,
        &format!(
            r#"(function() {{
                var texts = {texts_json};
                var wsCps = {ws_json};
                var counts = [];
                for (var i = 0; i < texts.length; i++) {{
                    counts.push({{
                        words: TbpAuthorCore.countSplitWords(texts[i]),
                        nonWs: TbpAuthorCore.countNonWhitespaceCodePoints(texts[i])
                    }});
                }}
                var wsFlags = wsCps.map(function(cp) {{ return TbpAuthorCore.isWsCodePoint(cp); }});

                function tg(opts) {{ return TbpAuthorCore.targetGaugeState(opts); }}
                var base = {{ kind: 'words', targetValue: 1000, plannedDurationMs: 100000, elapsedMs: 10000 }};
                function withA(a) {{
                    var o = {{ kind: base.kind, targetValue: base.targetValue, plannedDurationMs: base.plannedDurationMs, elapsedMs: base.elapsedMs, achieved: a }};
                    return tg(o);
                }}
                var g100 = withA(100), g101 = withA(101), g99 = withA(99), g80 = withA(80), g79 = withA(79);
                var redCurve = [799, 700, 500, 100].map(function(a) {{
                    return tg({{ kind: 'words', targetValue: 10000, plannedDurationMs: 100000, elapsedMs: 10000, achieved: a }}).intensity;
                }});
                var charsT = tg({{ kind: 'characters', targetValue: 100, text: 'a **b**\u00A0c🙂' }});
                var wordsT = tg({{ kind: 'words', targetValue: 10, text: 'a\u00A0b\u202Fc' }});
                var disabledT = tg({{ kind: 'words', targetValue: 0, text: 'abc' }});

                function time(el, dur, mandatory) {{
                    return TbpAuthorCore.timeGaugeState({{ elapsedMs: el, plannedDurationMs: dur, endAtScheduledTime: mandatory }});
                }}
                var tBefore = time(50000, 100000, false);
                var tAtEnd = time(100000, 100000, false);
                var tLate = [101000, 150000, 300000, 600000].map(function(el) {{ return time(el, 100000, false); }});
                var tLateMandatory = time(150000, 100000, true);
                var tNoDur = time(50000, null, false);

                // Degraded health tracker scenarios.
                var slow1 = new TbpAuthorCore.DegradedTracker();
                var s1a = slow1.recordAck(900, 1000);
                var s1b = slow1.recordAck(900, 2000); // 2 slow within 3s window -> still false

                var winTracker = new TbpAuthorCore.DegradedTracker();
                var w1 = winTracker.recordAck(900, 0);
                var w2 = winTracker.recordAck(900, 3500); // 2 slow spanning >=3s window -> true

                var d3 = new TbpAuthorCore.DegradedTracker();
                d3.recordAck(900, 0);
                d3.recordAck(900, 100);
                var d3Third = d3.recordAck(900, 200);
                // Medium acks do not clear degraded and do not advance recovery.
                var med1 = d3.recordAck(350, 1000);
                var med2 = d3.recordAck(350, 8000);
                // Healthy acks clear only after recoveryMs (10s) of sustained health.
                var hStart = d3.recordAck(100, 20000);
                var hMid = d3.recordAck(100, 29999);
                var hDone = d3.recordAck(100, 30000); // now - goodSinceMs == recoveryMs -> recovered

                // Medium ack during recovery resets the recovery window.
                var d4 = new TbpAuthorCore.DegradedTracker();
                d4.recordDisconnect();
                d4.recordAck(100, 1000); // goodSinceMs = 1000
                var medReset = d4.recordAck(350, 5000); // still degraded, goodSinceMs = null
                var afterResetEarly = d4.recordAck(100, 12000); // restarts goodSinceMs = 12000 -> still degraded
                var afterResetDone = d4.recordAck(100, 22000); // 22000 - 12000 == 10000 -> recovered

                var fTracker = new TbpAuthorCore.DegradedTracker();
                fTracker.recordFailure(0);
                fTracker.recordFailure(10);
                var fThird = fTracker.recordFailure(20);

                var discTracker = new TbpAuthorCore.DegradedTracker();
                var disc = discTracker.recordDisconnect();

                return {{
                    counts: counts, wsFlags: wsFlags,
                    g100: g100, g101: g101, g99: g99, g80: g80, g79: g79,
                    redCurve: redCurve, charsT: charsT, wordsT: wordsT, disabledT: disabledT,
                    tBefore: tBefore, tAtEnd: tAtEnd, tLate: tLate, tLateMandatory: tLateMandatory, tNoDur: tNoDur,
                    health: {{
                        s1a: s1a, s1b: s1b, w1: w1, w2: w2, d3Third: d3Third,
                        med1: med1, med2: med2, hStart: hStart, hMid: hMid, hDone: hDone,
                        medReset: medReset, afterResetEarly: afterResetEarly, afterResetDone: afterResetDone,
                        fThird: fThird, disc: disc
                    }}
                }};
            }})()"#
        ),
    );

    for (i, c) in out["counts"].as_array().unwrap().iter().enumerate() {
        let s = count_texts[i];
        assert_eq!(
            c["words"].as_u64().unwrap(),
            s.split_whitespace().count() as u64,
            "word count mismatch for {s:?}"
        );
        assert_eq!(
            c["nonWs"].as_u64().unwrap(),
            s.chars().filter(|ch| !ch.is_whitespace()).count() as u64,
            "non-whitespace count mismatch for {s:?}"
        );
    }
    for (i, f) in out["wsFlags"].as_array().unwrap().iter().enumerate() {
        let ch = char::from_u32(ws_points[i]).unwrap();
        assert_eq!(
            f.as_bool().unwrap(),
            ch.is_whitespace(),
            "isWsCodePoint mismatch for U+{:04X}",
            ws_points[i]
        );
    }

    assert_eq!(out["g100"]["level"], json!("green"));
    assert_eq!(out["g101"]["level"], json!("green"));
    assert_eq!(out["g99"]["level"], json!("orange"));
    assert_eq!(
        out["g80"]["level"],
        json!("orange"),
        "2% deficit boundary is orange"
    );
    assert_eq!(out["g80"]["deficit"], json!(20));
    assert_eq!(
        out["g79"]["level"],
        json!("red"),
        "just over 2% deficit is red"
    );
    assert_eq!(out["g79"]["deficit"], json!(21));

    let red_curve: Vec<f64> = out["redCurve"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    for w in red_curve.windows(2) {
        assert!(
            w[1] > w[0],
            "red intensity must strictly increase: {red_curve:?}"
        );
    }

    assert_eq!(out["charsT"]["achieved"], json!(8));
    assert_eq!(
        out["charsT"]["achieved"].as_i64().unwrap(),
        crate::performance::TargetKind::Characters.count_achieved("a **b**\u{00A0}c🙂")
    );
    assert_eq!(out["wordsT"]["achieved"], json!(3));
    assert_eq!(out["disabledT"]["enabled"], json!(false));
    assert_eq!(out["disabledT"]["level"], json!("none"));

    assert_ne!(out["tBefore"]["level"], json!("red"));
    assert_ne!(out["tAtEnd"]["level"], json!("red"));
    let t_late = out["tLate"].as_array().unwrap();
    let mut prev_int = 0.0;
    for tl in t_late {
        assert_eq!(tl["level"], json!("red"));
        let inten = tl["intensity"].as_f64().unwrap();
        assert!(
            inten > prev_int,
            "time red intensity must strictly increase"
        );
        prev_int = inten;
    }
    assert_ne!(out["tLateMandatory"]["level"], json!("red"));
    assert_eq!(out["tNoDur"]["enabled"], json!(false));

    let h = &out["health"];
    for k in ["s1a", "s1b", "w1"] {
        assert_eq!(h[k], json!(false), "health[{k}] expected false: {h}");
    }
    for k in [
        "w2",
        "d3Third",
        "med1",
        "med2",
        "hStart",
        "hMid",
        "medReset",
        "afterResetEarly",
        "fThird",
        "disc",
    ] {
        assert_eq!(
            h[k],
            json!(true),
            "health[{k}] expected true (still degraded): {h}"
        );
    }
    for k in ["hDone", "afterResetDone"] {
        assert_eq!(
            h[k],
            json!(false),
            "health[{k}] expected false (recovered): {h}"
        );
    }
}

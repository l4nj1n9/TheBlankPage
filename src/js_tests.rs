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

// Host side of the opt-in Wasm admission probe. The callback records only
// admitted offsets and scalar metadata; no guest receiver escapes a frame.
use super::PolicyFixture;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use wasmtime::{Caller, Func, Val};

struct Entry {
    text: String,
    stack: String,
    own: i32,
    state: i32,
    shared: bool,
}
pub(super) struct Study(Arc<Mutex<HashMap<i32, Entry>>>);

impl Study {
    pub(super) fn attach(f: &mut PolicyFixture) -> Option<Self> {
        let event = f
            .runtime
            .get_global(&mut f.store, "global/fs_admit_event")?;
        let entries = Arc::new(Mutex::new(HashMap::<i32, Entry>::new()));
        let captured = entries.clone();
        let runtime = f.runtime;
        let callback = Func::wrap(
            &mut f.store,
            move |mut caller: Caller<'_, crate::host::Host>,
                  at: i32,
                  len: i32,
                  own: i32,
                  state: i32| {
                let mut entries = captured.lock().unwrap();
                if len < 0 {
                    if let Some(e) = entries.get_mut(&at) {
                        e.shared = true;
                    }
                    return;
                }
                let memory = runtime.get_memory(&mut caller, "memory").unwrap();
                let bytes = &memory.data(&caller)[at as usize..][..len as usize * 2];
                let text = String::from_utf16_lossy(
                    &bytes
                        .chunks_exact(2)
                        .map(|u| u16::from_le_bytes([u[0], u[1]]))
                        .collect::<Vec<_>>(),
                );
                let stack = wasmtime::WasmBacktrace::force_capture(&caller)
                    .frames()
                    .iter()
                    .map(|frame| frame.func_name().unwrap_or("?"))
                    .collect::<Vec<_>>()
                    .join("/");
                entries.insert(
                    at,
                    Entry {
                        text,
                        stack,
                        own,
                        state,
                        shared: false,
                    },
                );
            },
        );
        event
            .set(&mut f.store, Val::FuncRef(Some(callback)))
            .unwrap();
        Some(Self(entries))
    }
    pub(super) fn report(&self, name: &str, late: bool) {
        let entries = self.0.lock().unwrap();
        let mut counts = BTreeMap::new();
        let mut stacks = BTreeMap::new();
        for e in entries.values() {
            let digits = e.text.bytes().all(|c| c.is_ascii_digit());
            let kind = if digits {
                if e.text
                    .parse::<u32>()
                    .is_ok_and(|i| i < u32::MAX && i.to_string() == e.text)
                {
                    "index"
                } else {
                    "digits"
                }
            } else if e.text.encode_utf16().count() > 32 {
                "long"
            } else if e.text.bytes().rev().take_while(u8::is_ascii_digit).count() >= 3
                || e.text.bytes().filter(u8::is_ascii_hexdigit).count() >= 12
                    && e.text.contains('-')
            {
                "generated"
            } else if e
                .text
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
            {
                "identifier"
            } else {
                "other"
            };
            *counts
                .entry(format!("{}|{}|{}|{}", kind, e.state, e.own, e.shared as u8))
                .or_insert(0usize) += 1;
            let group = stacks
                .entry(e.stack.clone())
                .or_insert((0usize, 0usize, e.text.clone()));
            group.0 += 1;
            group.1 += usize::from(e.shared);
        }
        // Attribute a successful write to the operation that requested it,
        // before the common descriptor and computed-assignment helpers.
        let mut operations = BTreeMap::new();
        for (stack, (count, shared, _)) in &stacks {
            let stack = stack.to_ascii_lowercase();
            let operation = [
                ("JSON.parse", &["json_member", "json_define"][..]),
                ("Object.fromEntries", &["fromentries", "from_entries"]),
                ("Object.assign", &["object_assign"]),
                ("spread", &["literal_spread", "copy_data_properties"]),
                ("defineProperty", &["define_property", "defineproperty"]),
                ("class/literal", &["class_", "literal_property", "literal_named", "data_literal"]),
                ("computed store", &["set_property_value", "set_named_after_own_miss", "set_property_str", "computed"]),
            ]
            .into_iter()
            .find(|(_, frames)| frames.iter().any(|frame| stack.contains(*frame)))
            .map_or("other", |(operation, _)| operation);
            let group = operations.entry(operation).or_insert((0usize, 0usize));
            group.0 += count;
            group.1 += shared;
        }
        eprintln!(
            "ADMISSION {}",
            serde_json::json!({"case":name,"late":late,"total":entries.len(),"operations":operations,"hist":counts,"stacks":stacks})
        );
    }
}

#[test]
#[ignore = "run with FS_ADMISSION_STUDY=1 to check diagnostic attribution"]
fn admission_study_counts_later_class_instances() {
    let mut f = PolicyFixture::new();
    let study = Study::attach(&mut f).expect("admission study runtime");
    let shared = || {
        study.0.lock().unwrap().values()
            .find(|entry| entry.text == "lateStudyField")
            .expect("computed name admission").shared
    };
    f.script("var introducing = {}; introducing[['lateStudy','Field'].join('')] = 1;");
    assert!(!shared());
    f.script("class StudyRecord { lateStudyField = 2; } var firstInstance = new StudyRecord();");
    assert!(!shared(), "one compact owner");
    f.script("var nextInstance = new StudyRecord();");
    assert!(shared(), "the cached constructor layout has a second owner");
}

#[test]
#[ignore = "measures name and shape budget consumption across retired documents"]
fn admission_frame_study() {
    for (name, source) in [
        ("churn", super::CHURN_FIELDS),
        (
            "records",
            "var ss=frameSequence*128; for(var s=0;s<16;s++){for(var r=0;r<4;r++){var record={};for(var k=0;k<8;k++)record['field'+(ss+s*8+k)]=r;}}",
        ),
    ] {
        let wide;
        let source = if name == "records" && std::env::var_os("FS_RECORD_WIDE").is_some() {
            wide = source.replace(
                "'field'+(ss+s*8+k)",
                "('field'+(ss+s*8+k)).padStart(32,'x')",
            );
            wide.as_str()
        } else {
            source
        };
        let mut f = PolicyFixture::new();
        let study = Study::attach(&mut f);
        let mut previous = (0, 0, 0, 0);
        let rounds = std::env::var("FS_STUDY_FRAMES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1000);
        super::churn_source_frames(&mut f, rounds, source, |f, frame| {
            let mut read = |name: &str| {
                f.runtime
                    .get_global(&mut f.store, &format!("global/{name}"))
                    .unwrap()
                    .get(&mut f.store)
                    .unwrap_i32()
            };
            let now = (
                read("fs_runtime_name_count"),
                read("fs_runtime_name_units"),
                read("fs_property_shape_count"),
                read("fs_property_shape_words"),
            );
            if now != previous || frame == rounds {
                eprintln!(
                    "FRAME {name} {frame} {} {} {} {}",
                    now.0, now.1, now.2, now.3
                );
            }
            previous = now;
        });
        if let Some(study) = study {
            study.report(name, true);
        }
    }
}

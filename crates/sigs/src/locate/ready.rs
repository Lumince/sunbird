//! `READY`, which Phoenix's session parses itself, past the gateway registry.

use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Reg,
      Value,
      flow,
   },
};

/// How many instructions open a READY caller before what tells it apart.
const HEAD: usize = 48;

/// `serde_json::from_slice::<Ready>`, `fn(out, &mut SliceRead)`, the first
/// call of the `READY` handler `ready`. The session's handler and its text
/// parse call it too.
pub fn ready_parse<'ix>(ix: &'ix Index<'ix>, ready: usize) -> Found<Func<'ix>> {
   let first = *ix
      .func(ready)?
      .calls()
      .first()
      .ok_or_else(|| format!("READY handler at {ready:#x} makes no call"))?;
   let parse = ix.func(first)?;
   let callers = parse.callers().len();
   if callers < 3 {
      return Err(format!(
         "READY's first call at {first:#x} has {callers} callers, too few for its parse"
      ));
   }
   Ok(parse)
}

/// `serde_json::from_slice::<ReadySupplemental>`, `fn(out, ptr, len) -> out`.
///
/// It is the `READY_SUPPLEMENTAL` handler's first call, which stores the text
/// it takes into its reader as it opens. Phoenix's session calls it on the
/// gateway frame too and never passes the event through the registry.
pub fn supplemental_text(ix: &Index<'_>, handler: usize) -> Found<usize> {
   let ptr = ix.isa.slot_arg(0).ok_or("no text argument register")?;
   let len = ix.isa.slot_arg(1).ok_or("no length argument register")?;
   let first = *ix
      .func(handler)?
      .calls()
      .first()
      .ok_or_else(|| format!("READY_SUPPLEMENTAL handler at {handler:#x} makes no call"))?;
   if !stores_text(&ix.func(first)?, ptr, len) {
      return Err(format!(
         "READY_SUPPLEMENTAL handler's first call at {first:#x} takes no text"
      ));
   }
   Ok(first)
}

/// The session's READY parse for text under 2 MB, `fn(out, ptr, len) -> out`:
/// the caller of [`ready_parse`] that stores the text it takes into its reader
/// as it opens.
pub fn ready_text(ix: &Index<'_>, parse: &Func<'_>) -> Found<usize> {
   let ptr = ix.isa.slot_arg(0).ok_or("no text argument register")?;
   let len = ix.isa.slot_arg(1).ok_or("no length argument register")?;
   parse
      .callers()
      .filter(|func| stores_text(func, ptr, len))
      .one("READY text parse")
      .map(|func| func.start)
}

/// The session's READY handler and the gateway frame's text accessor it reads
/// READY's text through.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ReadySource {
   /// The handler, a future's poll `fn(out, self, cx) -> out` that passes the
   /// text to [`ready_text`].
   pub handler: usize,
   /// `fn(&Arc<Frame>) -> &str`. Discord reads READY's text through it again
   /// after the parse to hydrate guilds from the spans the parse recorded.
   pub text:    usize,
}

/// The caller of [`ready_text`] at `text` and the call whose result it passes
/// as the text.
pub fn ready_source(ix: &Index<'_>, text: usize) -> Found<ReadySource> {
   let ptr = ix.isa.slot_arg(0).ok_or("no text argument register")?;
   let ret = ix.isa.ret();
   let mut found = Vec::new();
   for site in ix.call_sites(text) {
      let Some(caller) = ix.function(site) else {
         continue;
      };
      let steps = caller.steps();
      let Some(at) = steps.iter().position(|step| step.at == site) else {
         continue;
      };
      let Some(call) = steps[..at].iter().rposition(flow::calls) else {
         continue;
      };
      let Op::Call(source) = steps[call].op else {
         continue;
      };
      let mut fed = false;
      flow::follow(ix.isa, &steps[call + 1..=at], ret, |step, holds| {
         if step.at == site {
            fed = holds(ptr);
         }
      });
      if fed {
         found.push((caller.start, source));
      }
   }
   let (handler, text) = crate::only(found, "READY text source")?;
   Ok(ReadySource { handler, text })
}

/// What the READY handler logs when its walk over READY's text gives up and
/// parses it whole.
const WALKED: &[u8] = b"READY's walk fell back to one whole parse";
/// The size up to which the handler parses READY in one piece (2 MB), which it
/// compares the text's length with right after reading it.
const WHOLE: u64 = 0x20_0001;

/// [`ReadySource`] where no [`ready_text`] is left (101686 walks every READY):
/// the caller of the walk that reads the text and at once compares its length,
/// the second return register, with [`WHOLE`].
pub fn walked_source(ix: &Index<'_>) -> Found<ReadySource> {
   let mut found = Vec::new();
   for walk in ix.literal(WALKED).iter() {
      for caller in walk.callers().iter() {
         let steps = caller.steps();
         for (at, step) in steps.iter().enumerate() {
            let Op::Call(text) = step.op else {
               continue;
            };
            let compares = steps[at + 1..]
               .iter()
               .take(3)
               .any(|next| matches!(next.op, Op::Cmp { value: WHOLE, .. }));
            if compares {
               found.push((caller.start, text));
            }
         }
      }
   }
   found.sort_unstable();
   found.dedup();
   let (handler, text) = crate::only(found, "READY text reads")?;
   Ok(ReadySource { handler, text })
}

/// [`ready_source`] through [`ready_text`], or [`walked_source`] when the
/// handler has no text parse of its own.
pub fn any_source(ix: &Index<'_>, parse: &Func<'_>) -> Found<ReadySource> {
   ready_text(ix, parse)
      .and_then(|text| ready_source(ix, text))
      .or_else(|err| walked_source(ix).map_err(|walked| format!("{err}; {walked}")))
}

/// [`any_source`] from the registry's `READY` handler. 2.0.102043 for Linux
/// leaves the handler's parse only two callers, too few for [`ready_parse`] to
/// know it by, and its session walks READY.
pub fn source_of(ix: &Index<'_>, ready: usize) -> Found<ReadySource> {
   ready_parse(ix, ready)
      .and_then(|parse| any_source(ix, &parse))
      .or_else(|err| walked_source(ix).map_err(|walked| format!("{err}; {walked}")))
}

/// Whether `func` stores `ptr` and `len` as it got them to adjacent words.
fn stores_text(func: &Func<'_>, ptr: Reg, len: Reg) -> bool {
   let mut live = 1_u32 << ptr | 1 << len;
   let mut stored = Vec::<(Reg, Reg, isize)>::new();
   for step in func.head(HEAD) {
      let mut store = |value: Reg, base: Reg, offset: isize| {
         if live & 1 << value != 0 {
            stored.push((value, base, offset));
         }
      };
      match step.op {
         Op::Store {
            value: Value::Reg(value),
            base,
            offset,
            size: 8,
         } => store(value, base, offset),
         Op::StorePair {
            values: [first, second],
            base,
            offset,
            size: 8,
         } => {
            store(first, base, offset);
            store(second, base, offset + 8);
         },
         _ => {},
      }
      live &= !step.writes;
   }
   stored
      .iter()
      .any(|&(value, base, offset)| value == ptr && stored.contains(&(len, base, offset + 8)))
}

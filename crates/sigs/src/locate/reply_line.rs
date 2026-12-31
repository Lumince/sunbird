//! The line above a reply that shows the message it answers, where
//! `message-reply` decorations draw.

use crate::{
   Found,
   index::{
      Index,
      Isa,
   },
   locate::{
      abi::{
         Abi,
         Arg,
      },
      hookable,
      stack_arity,
   },
   one,
};

/// `reply_line(node, &reply, message id, &colors, ..) -> node`, which adds the
/// avatar, the author and the start of the message to `node`.
///
/// It names the line and its "(edited)" mark by the reply's own id. `None` off
/// x86-64, where nothing hooks it.
pub fn reply_line(ix: &Index<'_>) -> Found<Option<usize>> {
   /// Seven arguments on 2.0.101321, nine on 2.0.101652 and 2.0.102043. The
   /// hook passes nine on.
   const ARGS: [usize; 2] = [7, 9];
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Ok(None);
   }
   let found = ix
      .literal(b"reply-edited-")
      .and(&ix.literal(b"reply-flow-"))
      .iter()
      .map(|func| func.start)
      .collect::<Vec<_>>();
   let build = one("the reply line builder", &found)?;
   let args = stack_arity(ix, &ix.func(build)?);
   if !args.is_some_and(|args| ARGS.contains(&args)) {
      return Err(format!(
         "the reply line builder {build:#x} takes {args:?} arguments, not {ARGS:?}"
      ));
   }
   Abi::plain(&[Arg::Ptr, Arg::Ptr, Arg::Scalar, Arg::Ptr]).check(
      ix,
      "the reply line builder",
      build,
   )?;
   hookable(ix, build)?;
   Ok(Some(build))
}

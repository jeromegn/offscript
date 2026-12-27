# Resuming async functions

When an async function resumes after `await`, the runtime uses the
continuation’s strictness. This lets a continuation that needs no other
caller state skip saving and restoring the current function and home object.

The compiler marks the closure that resumes an async function after
`await`. It uses the existing proof that drops an unread home object. None of
the code the closure can reach reads the calling context. A body that uses
`super`, or that the unit does not contain, keeps the full call. The runtime
still counts one call level for each resumption.

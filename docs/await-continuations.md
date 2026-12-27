# Await continuations

An activation of a compiled async function has one continuation `Function`,
created at its first `await`. The frame records which `await` it is suspended
at, and the continuation branches to the code after it. A function with a
single `await` stores no index and needs no branch.

An activation waits at one place at a time. Its continuation is removed from
the promise and from the job queue before it runs, so the next `await` can
reuse it.

The continuation is also the promise reaction. While the promise is pending,
the continuation's unused property slot holds the job owner (the
`AsyncLocalStorage` frame or HTTP request). Settling the promise moves the
owner to the queued job and clears the slot. JavaScript cannot reach a
continuation, so it cannot see the slot. Other reactions still use
`PromiseReaction`.

#!/usr/bin/env python3
"""Explore the small handoff model in docs/unikernel-volume-migration.md.

One volume, one move, one late source commit and one old destination reader.
Only durable facts and outstanding operations survive between steps. The
driver can lose any reply and start again from the same facts.
"""

from collections import deque
from dataclasses import dataclass, replace


@dataclass(frozen=True)
class State:
    route: str = "moving"  # Other decisions are "B" or "abort".
    source: str = "open"  # Old session, fenced, or reopened at a new epoch.
    pending: bool = True  # An old session read the fence before the move.
    ack: int = 0  # Version of the last acknowledged source write.
    cut: int = -1  # Version sealed into the immutable export.
    pin: bool = False
    replica: int = -1  # Version of the verified destination copy.
    root: str = "none"  # Destination dependency set, remote or local.
    serving_b: bool = False
    reader: str = "none"  # One possible reader of a retired remote root.


def steps(s, policy, fault):
    if s.pending:
        if s.source == "open" or fault == "skip fence validation":
            yield "ack old write", replace(s, ack=1, pending=False)
        else:
            yield "reject old write", replace(s, pending=False)
    if s.route == "moving":
        yield "decide abort", replace(s, route="abort")
        if s.source == "open":
            yield "fence A", replace(s, source="fenced")
            if s.ack == 0 and s.replica < 0:
                yield "pre-copy v0", replace(s, replica=0)
        elif s.cut < 0:
            yield "export and pin", replace(s, cut=s.ack, pin=True)
        elif s.root == "none":
            yield "stage B", replace(s, root="remote")
        elif policy == "fast" or s.root == "local" or fault == "skip independence":
            yield "decide B", replace(s, route="B")
    if s.route == "abort":
        if s.root != "none":
            yield "discard staged B", replace(s, root="none")
        if s.source != "reopened":
            yield "reopen A at new epoch", replace(s, source="reopened")
    if s.route == "B":
        if not s.serving_b:
            yield "activate B", replace(s, serving_b=True)
        elif s.root == "remote" and s.reader == "none":
            yield "read old root", replace(s, reader="active")
        if fault == "rollback on timeout" and s.source == "fenced":
            yield "assume abort", replace(s, source="reopened")
    if s.route != "abort" and s.cut >= 0 and s.replica != s.cut:
        yield "copy final version", replace(s, replica=s.cut)
    if s.root == "remote" and s.route != "abort":
        if s.replica == s.cut or (fault == "reuse stale copy" and s.replica >= 0):
            yield "publish local root", replace(s, root="local")
    if s.reader == "active":
        yield "drain reader", replace(s, reader="done")
    if s.pin and (s.root == "local" or (s.route == "abort" and s.root == "none")):
        if s.reader != "active" or fault == "skip reader drain":
            yield "release source pin", replace(s, pin=False)


def unsafe(s, policy):
    if s.serving_b and (s.route != "B" or s.source != "fenced"):
        return "two possible writers"
    if s.route == "B" and (s.cut != s.ack or s.root == "none"):
        return "lost acknowledged write"
    if s.root == "local" and s.replica != s.cut:
        return "wrong replica"
    if (s.root == "remote" or s.reader == "active") and not s.pin:
        return "source GC can break a read"
    if policy == "independent" and s.route == "B" and s.root != "local":
        return "source outage can break independent cutover"


def explore(policy, fault=None):
    queue = deque([(State(), ())])
    seen = {State()}
    terminals = set()
    active_roots = set()
    while queue:
        state, path = queue.popleft()
        if state.serving_b:
            active_roots.add(state.root)
        error = unsafe(state, policy)
        if error:
            return len(seen), (error, path)
        edges = list(steps(state, policy, fault))
        if not edges:
            committed = state.serving_b and state.root == "local"
            aborted = state.source == "reopened" and state.root == "none"
            if state.pin or not (committed or aborted):
                raise RuntimeError(f"stuck after {path}")
            terminals.add(state.route)
        for event, successor in edges:
            if successor not in seen:
                seen.add(successor)
                queue.append((successor, path + (event,)))
    if terminals != {"abort", "B"}:
        raise RuntimeError(f"missing outcomes {terminals}")
    expected = {"local", "remote"} if policy == "fast" else {"local"}
    if active_roots != expected:
        raise RuntimeError(f"unexpected active roots {active_roots}")
    return len(seen), None


def main():
    for policy in ("fast", "independent"):
        count, error = explore(policy)
        if error:
            raise RuntimeError(error)
        print(f"{policy} passed in {count} reachable states")
    for policy, fault, expected in [
        ("fast", "skip fence validation", "lost acknowledged write"),
        ("fast", "rollback on timeout", "two possible writers"),
        ("fast", "skip reader drain", "source GC can break a read"),
        ("independent", "skip independence", "source outage can break independent cutover"),
        ("independent", "reuse stale copy", "wrong replica"),
    ]:
        _, error = explore(policy, fault)
        if not error or error[0] != expected:
            raise RuntimeError(f"unexpected result for {fault} {error}")
        print(f"Detected {fault} via {' -> '.join(error[1])}")


if __name__ == "__main__":
    main()

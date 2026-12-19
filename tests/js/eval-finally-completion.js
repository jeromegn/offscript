// The whole-program runner can omit dynamic evaluation. Exercise both eval
// entry points on hosts that support it without requiring direct eval there.
if (typeof globalThis.eval === "function") {
    const direct = new Function("source", "return eval(source)");
    const strict = new Function("source", '"use strict"; return eval(source)');
    for (const evaluate of [globalThis.eval, direct, strict]) {
        const check = (code, expected) => {
            const value = evaluate(code);
            if (value !== expected) throw new Error(code + " returned " + value);
        };
        check("try { 7; } finally { 11; }", 7);
        check("try { 7; throw 9; } catch (e) {}", undefined);
        check("try { 7; throw 9; } catch (e) {} finally { 11; }", undefined);
        check("try { throw 8; } catch (e) { e; } finally { 11; }", 8);
        for (const jump of ["break", "continue"]) {
            for (const body of ["7;", "throw 8;"]) {
                const start = "do { try { " + body + " } catch (e) { e; } finally { ";
                const end = jump + "; } } while (false);";
                check(start + end, undefined);
                check(start + "11; " + end, 11);
            }
        }
        check("outer: { try { 7; } finally { break outer; } }", undefined);
    }
    // The VM server fixture calls this after its startup snapshot.
    globalThis.dynamicResult = () => String(direct("6 * 7"));
}

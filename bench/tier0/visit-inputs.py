"""Generate two-visit inputs and check each turn against Node's classic-script result."""
import argparse
import json
from pathlib import Path
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("output", type=Path)
parser.add_argument("--handlebars", type=Path)
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=True)
bench = Path(__file__).resolve().parents[1]
for workload, repetitions in [("app-vdom", 3), ("app-templating", 2), ("app-classes", 6), ("handlebars", 1)]:
    if workload == "handlebars":
        if args.handlebars is None:
            continue
        source = ('if(typeof performance==="undefined")globalThis.performance={now:Date.now};'
                  'if(typeof __offscriptTTInstall==="function")__offscriptTTInstall(function(x){return x},function(x){return x});\n')
        source += (args.handlebars / "handlebars.min.js").read_text() + ";\n" + (args.handlebars / "fixture.js").read_text()
        expression = "measureTodoTemplate(Handlebars).checksum"
    else:
        root = bench / "workloads" / workload
        source = (bench / "lib/prelude.js").read_text()
        for part in json.loads((root / "workload.json").read_text())["parts"]:
            source += "\n" + (root / part).read_text()
        source += "\nif (__bench.setup) __bench.setup();"
        expression = "__bench.check(__bench.run())"
    source += "\nfunction visitWork() { return String(" + expression + "); }"
    # Node's vm creates a classic-script realm without CommonJS 'module'.
    runner = 'let c=require("vm").createContext({console}); console.log(JSON.stringify(require("vm").runInContext(require("fs").readFileSync(0,"utf8"),c)))'
    values = json.loads(subprocess.check_output(["node", "-e", runner], input=source +
        f"\nArray.from({{length:{repetitions * 3}}}, () => visitWork())", text=True))
    source += "\nvar visitIndex=0, visitExpected=" + json.dumps(values) + ";"
    driver = f"for(let r=0;r<{repetitions};r++)if(visitWork()!==visitExpected[visitIndex++])throw Error('visit digest');"
    (args.output / (workload + ".src")).write_text(source)
    (args.output / (workload + ".driver")).write_text(driver)

globalThis.__offscriptInvoke = function(name, text) {
    try {
        const fn = globalThis[name];
        if (typeof fn !== "function" || !Object.hasOwn(globalThis, name))
            return "!missing function " + name;
        const result = fn(JSON.parse(text));
        if (result != null && typeof result.then === "function")
            return "!expected a synchronous result";
        const json = JSON.stringify(result);
        return json === undefined ? "!expected a JSON result" : json;
    } catch (error) {
        return "!" + String(error);
    }
};

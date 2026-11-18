function pageWork(reps) {
    let total = 0;
    for (let i = 0; i < reps; i++) {
        total = (total + "ferroscr".charCodeAt(i & 7)) | 0;
    }
    return total;
}

function pageMain(reps) {
    const shim = shimWork(reps);
    const page = pageWork(reps * 2);
    const count = reps * 4;
    let total = 0;
    for (let i = 0; i < count; i++) {
        total = (total + "ferroscr".charCodeAt(i & 7)) | 0;
    }
    return shim + page + total;
}

if (pageMain(4000000) !== 3045000000) throw new Error("profile workload result");

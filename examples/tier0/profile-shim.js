function shimWork(reps) {
    let total = 0;
    for (let i = 0; i < reps; i++) {
        total = (total + "ferroscr".charCodeAt(i & 7)) | 0;
    }
    return total;
}

(function(seed) {
    var readBeforeDeclaration = read();
    var streamedBindingWithALongDecodedName00 = seed + 0;
    var streamedBindingWithALongDecodedName01 = seed + 1;
    var streamedBindingWithALongDecodedName02 = seed + 2;
    var streamedBindingWithALongDecodedName03 = seed + 3;
    var streamedBindingWithALongDecodedName04 = seed + 4;
    var streamedBindingWithALongDecodedName05 = seed + 5;
    var streamedBindingWithALongDecodedName06 = seed + 6;
    var streamedBindingWithALongDecodedName07 = seed + 7;
    var streamedBindingWithALongDecodedName08 = seed + 8;
    var streamedBindingWithALongDecodedName09 = seed + 9;
    var streamedBindingWithALongDecodedName10 = seed + 10;
    var streamedBindingWithALongDecodedName11 = seed + 11;
    var streamedBindingWithALongDecodedName12 = seed + 12;
    var streamedBindingWithALongDecodedName13 = seed + 13;
    var streamedBindingWithALongDecodedName14 = seed + 14;
    var streamedBindingWithALongDecodedName15 = seed + 15;
    var streamedBindingWithALongDecodedName16 = seed + 16;
    var streamedBindingWithALongDecodedName17 = seed + 17;
    var streamedBindingWithALongDecodedName18 = seed + 18;
    var streamedBindingWithALongDecodedName19 = seed + 19;
    var streamedBindingWithALongDecodedName20 = seed + 20;
    var streamedBindingWithALongDecodedName21 = seed + 21;
    var streamedBindingWithALongDecodedName22 = seed + 22;
    var streamedBindingWithALongDecodedName23 = seed + 23;
    var streamedBindingWithALongDecodedName24 = seed + 24;
    var streamedBindingWithALongDecodedName25 = seed + 25;
    var streamedBindingWithALongDecodedName26 = seed + 26;
    var streamedBindingWithALongDecodedName27 = seed + 27;
    var streamedBindingWithALongDecodedName28 = seed + 28;
    var streamedBindingWithALongDecodedName29 = seed + 29;
    var streamedBindingWithALongDecodedName30 = seed + 30;
    var streamedBindingWithALongDecodedName31 = seed + 31;
    var streamedBindingWithALongDecodedName32 = seed + 32;
    var streamedBindingWithALongDecodedName33 = seed + 33;
    var streamedBindingWithALongDecodedName34 = seed + 34;
    var streamedBindingWithALongDecodedName35 = seed + 35;
    var streamedBindingWithALongDecodedName36 = seed + 36;
    var streamedBindingWithALongDecodedName37 = seed + 37;
    var streamedBindingWithALongDecodedName38 = seed + 38;
    var streamedBindingWithALongDecodedName39 = seed + 39;
    var streamedBindingWithALongDecodedName40 = seed + 40;
    var streamedBindingWithALongDecodedName41 = seed + 41;
    var streamedBindingWithALongDecodedName42 = seed + 42;
    var streamedBindingWithALongDecodedName43 = seed + 43;
    var streamedBindingWithALongDecodedName44 = seed + 44;
    var streamedBindingWithALongDecodedName45 = seed + 45;
    var streamedBindingWithALongDecodedName46 = seed + 46;
    var streamedBindingWithALongDecodedName47 = seed + 47;
    var streamedBindingWithALongDecodedNam\u006500 = seed + 100;
    var caféWithALongDecodedBindingName = 4;
    var caf\u00e9WithALongDecodedBindingName = 5;
    var supplementary = {"streamedPropertyWithAnAstralCharacter😀": 9};
    var escaped = {"streamedPropertyWithAnAstralCharacter\ud83d\ude00": 11};
    // Exercise packed names at the seven-byte boundary, decoded aliases,
    // empty keys and embedded NULs while the streamed name table grows.
    var packed = {"": 1, "a": 2, "abcdefg": 3, "abcdefgh": 4,
        "a\u0000b": 5, "é": 6, "😀": 7};
    packed["\u0061bcdefg"] += 10;
    packed["a\x00b"] += 20;
    packed["\u00e9"] += 30;
    if (Object.keys(packed).join("|") !== "|a|abcdefg|abcdefgh|a\u0000b|é|😀"
        || packed[""] !== 1 || packed.a !== 2 || packed.abcdefg !== 13
        || packed.abcdefgh !== 4 || packed["a\u0000b"] !== 25
        || packed.é !== 36 || packed["😀"] !== 7)
        throw new Error("packed name identity and order");
    function read() {
        return streamedBindingWithALongDecodedName00;
    }
    function total() {
        return streamedBindingWithALongDecodedName00 +
            streamedBindingWithALongDecodedName01 +
            streamedBindingWithALongDecodedName02 +
            streamedBindingWithALongDecodedName03 +
            streamedBindingWithALongDecodedName04 +
            streamedBindingWithALongDecodedName05 +
            streamedBindingWithALongDecodedName06 +
            streamedBindingWithALongDecodedName07 +
            streamedBindingWithALongDecodedName08 +
            streamedBindingWithALongDecodedName09 +
            streamedBindingWithALongDecodedName10 +
            streamedBindingWithALongDecodedName11 +
            streamedBindingWithALongDecodedName12 +
            streamedBindingWithALongDecodedName13 +
            streamedBindingWithALongDecodedName14 +
            streamedBindingWithALongDecodedName15 +
            streamedBindingWithALongDecodedName16 +
            streamedBindingWithALongDecodedName17 +
            streamedBindingWithALongDecodedName18 +
            streamedBindingWithALongDecodedName19 +
            streamedBindingWithALongDecodedName20 +
            streamedBindingWithALongDecodedName21 +
            streamedBindingWithALongDecodedName22 +
            streamedBindingWithALongDecodedName23 +
            streamedBindingWithALongDecodedName24 +
            streamedBindingWithALongDecodedName25 +
            streamedBindingWithALongDecodedName26 +
            streamedBindingWithALongDecodedName27 +
            streamedBindingWithALongDecodedName28 +
            streamedBindingWithALongDecodedName29 +
            streamedBindingWithALongDecodedName30 +
            streamedBindingWithALongDecodedName31 +
            streamedBindingWithALongDecodedName32 +
            streamedBindingWithALongDecodedName33 +
            streamedBindingWithALongDecodedName34 +
            streamedBindingWithALongDecodedName35 +
            streamedBindingWithALongDecodedName36 +
            streamedBindingWithALongDecodedName37 +
            streamedBindingWithALongDecodedName38 +
            streamedBindingWithALongDecodedName39 +
            streamedBindingWithALongDecodedName40 +
            streamedBindingWithALongDecodedName41 +
            streamedBindingWithALongDecodedName42 +
            streamedBindingWithALongDecodedName43 +
            streamedBindingWithALongDecodedName44 +
            streamedBindingWithALongDecodedName45 +
            streamedBindingWithALongDecodedName46 +
            streamedBindingWithALongDecodedName47;
    }
    if (readBeforeDeclaration !== undefined || read() !== seed + 100)
        throw new Error("cross-group binding identity");
    if (total() !== 48 * seed + 1228 || caféWithALongDecodedBindingName !== 5)
        throw new Error("grown name index");
    if (supplementary["streamedPropertyWithAnAstralCharacter😀"] !== 9 ||
        escaped["streamedPropertyWithAnAstralCharacter\ud83d\ude00"] !== 11)
        throw new Error("decoded property identity");
})(7);
print("stream name index ok");

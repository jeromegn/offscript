/* Prefix offsets count UTF-16 code units: café, 漢字, 😀. */
(function(seed) {
    var café = seed;
    function résumé(value) { return café + value; }
    var arrow = value => résumé(value);
    var object = {
        'clé😀': café,
        get éclair() { return résumé(2); },
        méthode(value) { return arrow(value); }
    };
    class Boîte {
        valeur = café;
        lire() { return this.valeur; }
    }
    var source = 'function résumé(value) { return café + value; }';
    if (résumé.toString() !== source) throw new Error('function source offsets');
    if (arrow.toString() !== 'value => résumé(value)') throw new Error('arrow source offsets');
    if (object.méthode.toString() !== 'méthode(value) { return arrow(value); }') throw new Error('method source offsets');
    if (Boîte.toString() !== 'class Boîte {\n        valeur = café;\n        lire() { return this.valeur; }\n    }') throw new Error('class source offsets');
    if (object['clé😀'] !== 7 || object.éclair !== 9 || object.méthode(3) !== 10
        || new Boîte().lire() !== 7) throw new Error('Unicode names and captures');
    if (Object.keys(object).join(',') !== 'clé😀,éclair,méthode') throw new Error('Unicode property order');
    café = 11;
    if (arrow(2) !== 13 || new Boîte().lire() !== 11) throw new Error('Unicode mutable capture');
    print('stream Unicode offsets');
})(7);

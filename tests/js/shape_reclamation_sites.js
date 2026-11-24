function shapeReclamationRead(object) {
    return object.marker;
}

function shapeReclamationCall(object) {
    return object.action();
}

function shapeReclamationInherited(object) {
    return object.inherited;
}

function shapeReclamationArray(array) {
    return array.marker;
}

function shapeReclamationAccessor(object) {
    return object.accessor;
}

const shapeReclamationSurvivor = {marker: 17, action() { return 19; }};
const shapeReclamationPrototype = {inherited: 23};
const shapeReclamationChild = Object.create(shapeReclamationPrototype);

function shapeReclamationSites(afterRetirement) {
    const own = afterRetirement ? {other: -1, marker: 7} : {marker: 7, old: -1};
    const action = afterRetirement
        ? {other: 0, action() { return 11; }}
        : {action() { return 11; }, old: 0};
    const child = afterRetirement
        ? Object.create({padding: 0, inherited: 13})
        : Object.create({inherited: 13, padding: 0});
    const array = [];
    if (afterRetirement) array.padding = -1;
    array.marker = 29;
    if (!afterRetirement) array.padding = -1;
    const accessor = afterRetirement ? {other: -1, get accessor() { return 31; }} :
        {get accessor() { return 31; }, old: -1};
    for (let i = 0; i < 32; ++i) {
        if (shapeReclamationRead(own) !== 7 || shapeReclamationCall(action) !== 11 ||
            shapeReclamationInherited(child) !== 13 || shapeReclamationArray(array) !== 29 ||
            shapeReclamationAccessor(accessor) !== 31) {
            throw new Error("read site returned a slot from a previous layout");
        }
        if (shapeReclamationRead(shapeReclamationSurvivor) !== 17 ||
            shapeReclamationCall(shapeReclamationSurvivor) !== 19 ||
            shapeReclamationInherited(shapeReclamationChild) !== 23) {
            throw new Error("read site lost a surviving layout");
        }
    }
}

shapeReclamationSites(false);

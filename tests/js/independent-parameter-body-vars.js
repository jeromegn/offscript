function independentBodyCopy(independentParameterValue = () => independentParameterValue) {
    var independentParameterValue;
    var independentParameterValue;
    var originalParameter = independentParameterValue;
    independentParameterValue = 43;
    return [originalParameter, originalParameter(), independentParameterValue];
}
var copiedParameter = independentBodyCopy();
if (copiedParameter[0] !== copiedParameter[1] || copiedParameter[2] !== 43) {
    throw Error('separate parameter and body environments');
}
function independentPattern({ independentPatternName } = { independentPatternName: 17 }) {
    var independentPatternName;
    var independentPatternName;
    return independentPatternName;
}
if (independentPattern() !== 17) throw Error('destructured parameter copy');
var independentArrow = (independentArrowName = () => independentArrowName) => {
    var independentArrowName;
    var independentArrowName;
    return independentArrowName;
};
var arrowParameter = independentArrow();
if (arrowParameter() !== arrowParameter) throw Error('arrow parameter copy');
function* independentGenerator(independentGeneratorName = () => independentGeneratorName) {
    var independentGeneratorName;
    var independentGeneratorName;
    yield independentGeneratorName;
}
var generatorParameter = independentGenerator().next().value;
if (generatorParameter() !== generatorParameter) throw Error('generator parameter copy');
print('independent body vars passed');

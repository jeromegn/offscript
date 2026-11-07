var parameterArgumentsStep = 0;
function parameterArgumentsCheck(value) { parameterArgumentsStep++; if (!value) throw new Error('parameter arguments environment '+parameterArgumentsStep); }
function argumentsDefaultInitialized(h = () => arguments) {
    var arguments = 0;
    parameterArgumentsCheck(arguments === 0);
    parameterArgumentsCheck(arguments !== h());
}
function argumentsDefaultUninitialized(h = () => arguments) {
    var arguments;
    parameterArgumentsCheck(arguments !== undefined);
    parameterArgumentsCheck(h() === arguments);
    arguments = 0;
    parameterArgumentsCheck(arguments === 0);
    parameterArgumentsCheck(arguments !== h());
}
argumentsDefaultInitialized();
argumentsDefaultUninitialized();

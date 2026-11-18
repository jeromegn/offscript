'use strict';
var RangeErrorCtor=context[2];
var invoke=context[3];
var stringSplit=context[4];
var arrayFromList=context[20];
var create=context[24];
var builtin=context[26];
var call=context[34];
var ToString=context[51];
var CALENDARS=context[54];
var SANCTIONED_UNITS=context[55];
  function createSupportedValuesOf() {
    var cache=create(null);
    return builtin(({supportedValuesOf(key){
      key=ToString(key);
      if(key==='calendar')return arrayFromList(CALENDARS);
      if(key==='unit')return arrayFromList(SANCTIONED_UNITS);
      if(key!=='collation'&&key!=='currency'&&key!=='numberingSystem'&&key!=='timeZone')throw new RangeErrorCtor('Invalid key: '+key);
      var values=cache[key];if(values===undefined){var text=call(19,key);values=text===''?[]:invoke(stringSplit,text,',');cache[key]=values;}
      return arrayFromList(values);
    }}).supportedValuesOf,'supportedValuesOf');
  }


return createSupportedValuesOf();

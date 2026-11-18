'use strict';
var slotsOf=context[0];
var TypeErrorCtor=context[1];
var RangeErrorCtor=context[2];
var invoke=context[3];
var stringSplit=context[4];
var stringSlice=context[5];
var charCodeAt=context[7];
var toLowerCase=context[8];
var toUpperCase=context[9];
var isAsciiLetters=context[10];
var isDigit=context[11];
var isUnicodeType=context[12];
var GetOption=context[13];
var CanonicalizeLocaleList=context[16];
var ResolveLocale=context[17];
var SupportedLocales=context[18];
var includes=context[22];
var init=context[23];
var create=context[24];
var ObjectCtor=context[25];
var builtin=context[26];
var constructorFor=context[27];
var methods=context[29];
var defineProperty=context[30];
var call=context[34];
var OP_CANONICALIZE=context[35];
var ToString=context[51];
var isObject=context[53];
var indexIn=context[56];
var GetOptionsObject=context[57];
  function createDisplayNames() {
    var KIND=8,types=['language','region','script','currency','calendar','dateTimeField'],styles=['long','short','narrow'],nextId=1;
    var prototype=create(ObjectCtor.prototype);
    function record(value){var s=slotsOf(value,KIND);if(s===undefined)throw new TypeErrorCtor('Incompatible Intl.DisplayNames receiver');return s;}
    var DisplayNames=function DisplayNames(locales,options){
      if(new.target===undefined)throw new TypeErrorCtor('Intl.DisplayNames requires new');
      var proto=new.target.prototype;
      var requested=CanonicalizeLocaleList(locales);options=GetOptionsObject(options);
      GetOption(options,'localeMatcher','string',['lookup','best fit'],'best fit');
      var resolved=ResolveLocale(requested,create(null),[],function(){});
      var style=GetOption(options,'style','string',styles,'long');
      var type=GetOption(options,'type','string',types,undefined);if(type===undefined)throw new TypeErrorCtor('DisplayNames requires a type');
      var fallback=GetOption(options,'fallback','string',['code','none'],'code');
      var display=GetOption(options,'languageDisplay','string',['dialect','standard'],'dialect');
      return init(create(isObject(proto)?proto:prototype),KIND,[resolved.locale,resolved.dataLocale,type,style,fallback,display,nextId++]);
    };
    builtin(DisplayNames,'DisplayNames',true);constructorFor(DisplayNames,prototype,'Intl.DisplayNames',2);
    function canonical(type,code){
      if(type==='language'){
        code=call(OP_CANONICALIZE,code);var a=invoke(stringSplit,code,'-');for(var i=0;i<a.length;i++)if(a[i].length===1)throw new RangeErrorCtor('Invalid language code');return code;
      }
      if(type==='region'){if(!isAsciiLetters(code,2)&&!(code.length===3&&isDigit(invoke(charCodeAt,code,0))&&isDigit(invoke(charCodeAt,code,1))&&isDigit(invoke(charCodeAt,code,2))))throw new RangeErrorCtor('Invalid region code');return invoke(toUpperCase,code);}
      if(type==='script'){if(!isAsciiLetters(code,4))throw new RangeErrorCtor('Invalid script code');return invoke(toUpperCase,invoke(stringSlice,code,0,1))+invoke(toLowerCase,invoke(stringSlice,code,1));}
      if(type==='currency'){if(!isAsciiLetters(code,3))throw new RangeErrorCtor('Invalid currency code');return invoke(toUpperCase,code);}
      if(type==='calendar'){if(!isUnicodeType(code))throw new RangeErrorCtor('Invalid calendar code');return invoke(toLowerCase,code);}
      if(!includes(['era','year','quarter','month','weekOfYear','weekday','day','dayPeriod','hour','minute','second','timeZoneName'],code))throw new RangeErrorCtor('Invalid dateTimeField code');return code;
    }
    methods(DisplayNames,['supportedLocalesOf',({supportedLocalesOf(locales){return SupportedLocales(CanonicalizeLocaleList(locales),arguments[1]);}}).supportedLocalesOf]);
    methods(prototype,[
      'of',({of(code){var s=record(this);code=canonical(s[2],ToString(code));var result=call(600,s[1],s[6],indexIn(types,s[2]),indexIn(styles,s[3]),s[5]==='standard'?1:0,s[4]==='none'?1:0,code);return result===undefined&&s[4]==='code'?code:result;}}).of,
      'resolvedOptions',({resolvedOptions(){var s=record(this),result={locale:s[0],style:s[3],type:s[2],fallback:s[4]};if(s[2]==='language')defineProperty(result,'languageDisplay',{value:s[5],writable:true,enumerable:true,configurable:true});return result;}}).resolvedOptions
    ]);
    return DisplayNames;
  }


return createDisplayNames();

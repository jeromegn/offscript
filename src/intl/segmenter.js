'use strict';
var slotsOf=context[0];
var TypeErrorCtor=context[1];
var RangeErrorCtor=context[2];
var invoke=context[3];
var stringSplit=context[4];
var stringSlice=context[5];
var stringIndexOf=context[6];
var charCodeAt=context[7];
var toLowerCase=context[8];
var toUpperCase=context[9];
var isAsciiLetters=context[10];
var isDigit=context[11];
var isUnicodeType=context[12];
var GetOption=context[13];
var CoerceOptionsToObject=context[14];
var GetNumberOption=context[15];
var CanonicalizeLocaleList=context[16];
var ResolveLocale=context[17];
var SupportedLocales=context[18];
var numberingSystemData=context[19];
var arrayFromList=context[20];
var append=context[21];
var includes=context[22];
var init=context[23];
var create=context[24];
var ObjectCtor=context[25];
var builtin=context[26];
var constructorFor=context[27];
var getter=context[28];
var methods=context[29];
var defineProperty=context[30];
var iteratorSymbol=context[31];
var toStringTag=context[32];
var floor=context[33];
var call=context[34];
var OP_CANONICALIZE=context[35];
var OP_DEFAULT_LOCALE=context[36];
var OP_BEST_AVAILABLE=context[37];
var removeUnicodeExtension=context[38];
var unicodeExtension=context[39];
var unicodeKeyword=context[40];
var numberToDecimal=context[41];
var NumberFormatPrototype=context[42];
var InitializeNumberFormat=context[43];
var NUMBER_FORMAT=context[44];
var FormatNumeric=context[45];
var numberCall=context[46];
var OP_NF_FORMAT_PARTS=context[47];
var partsArray=context[48];
var listLiterals=context[49];
var BigIntCtor=context[50];
var ToString=context[51];
var ToNumber=context[52];
var isObject=context[53];
var CALENDARS=context[54];
var SANCTIONED_UNITS=context[55];
var indexIn=context[56];
var GetOptionsObject=context[57];
  function createSegmenter() {
    var KIND=9,SEGMENTS=10,ITERATOR=11,granularities=['grapheme','word','sentence'],nextId=1;
    var prototype=create(ObjectCtor.prototype),segmentsPrototype=create(ObjectCtor.prototype),iteratorPrototype=create(init(undefined,-3));
    function record(value,kind){var s=slotsOf(value,kind);if(s===undefined)throw new TypeErrorCtor('Incompatible Intl.Segmenter receiver');return s;}
    var Segmenter=function Segmenter(){
      if(new.target===undefined)throw new TypeErrorCtor('Intl.Segmenter requires new');
      var proto=new.target.prototype,requested=CanonicalizeLocaleList(arguments[0]),options=GetOptionsObject(arguments[1]);
      GetOption(options,'localeMatcher','string',['lookup','best fit'],'best fit');
      var resolved=ResolveLocale(requested,create(null),[],function(){});
      var granularity=GetOption(options,'granularity','string',granularities,'grapheme');
      return init(create(isObject(proto)?proto:prototype),KIND,[resolved.locale,resolved.dataLocale,granularity,nextId++]);
    };
    builtin(Segmenter,'Segmenter',true);constructorFor(Segmenter,prototype,'Intl.Segmenter',0);
    function boundaries(s){
      if(s[2]!==undefined)return s[2];var owner=s[0],text=call(700,owner[1],owner[3],indexIn(granularities,owner[2]),s[1]);
      var a=text===''?[]:invoke(stringSplit,text,',');for(var i=0;i<a.length;i++)a[i]=+a[i];s[2]=a;return a;
    }
    function data(s,a,i){var start=i===0?0:a[i-2],result={segment:invoke(stringSlice,s[1],start,a[i]),index:start,input:s[1]};
      if(s[0][2]==='word')defineProperty(result,'isWordLike',{value:a[i+1]!==0,writable:true,enumerable:true,configurable:true});return result;
    }
    methods(Segmenter,['supportedLocalesOf',({supportedLocalesOf(locales){return SupportedLocales(CanonicalizeLocaleList(locales),arguments[1]);}}).supportedLocalesOf]);
    methods(prototype,[
      'segment',({segment(input){var s=record(this,KIND);input=ToString(input);return init(create(segmentsPrototype),SEGMENTS,[s,input,undefined]);}}).segment,
      'resolvedOptions',({resolvedOptions(){var s=record(this,KIND);return {locale:s[0],granularity:s[2]};}}).resolvedOptions
    ]);
    methods(segmentsPrototype,['containing',({containing(index){var s=record(this,SEGMENTS);index=ToNumber(index);index=index!==index?0:index<0?-floor(-index):floor(index);
      if(index<0||index>=s[1].length)return undefined;
      var a=boundaries(s),lo=0,hi=a.length/2;while(lo<hi){var mid=floor((lo+hi)/2);if(a[mid*2]<=index)lo=mid+1;else hi=mid;}
      return data(s,a,lo*2);
    }}).containing]);
    defineProperty(segmentsPrototype,iteratorSymbol,{value:builtin(function(){var s=record(this,SEGMENTS);return init(create(iteratorPrototype),ITERATOR,[s,0]);},'[Symbol.iterator]'),writable:true,enumerable:false,configurable:true});
    methods(iteratorPrototype,['next',({next(){var state=record(this,ITERATOR),s=state[0];if(s===undefined)return {value:undefined,done:true};var a=boundaries(s),i=state[1];
      if(i>=a.length){state[0]=undefined;return {value:undefined,done:true};}state[1]=i+2;return {value:data(s,a,i),done:false};
    }}).next]);
    defineProperty(iteratorPrototype,toStringTag,{value:'Segmenter String Iterator',writable:false,enumerable:false,configurable:true});
    return Segmenter;
  }


return createSegmenter();

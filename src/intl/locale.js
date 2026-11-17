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
  function createLocale() {
    var LOCALE = 7;
    function record(value) {
      var s = slotsOf(value, LOCALE);
      if (s === undefined) throw new TypeErrorCtor('Intl.Locale method called on incompatible receiver');
      return s;
    }
    function parseTag(tag) {
      var a = invoke(stringSplit, tag, '-'), i=1, script, region;
      if (i<a.length && a[i].length===4 && isAsciiLetters(a[i],4)) script=a[i++];
      if (i<a.length && (a[i].length===2 || a[i].length===3 && a[i]>='000' && a[i]<='999')) region=a[i++];
      var variants='',end=i;
      while(end<a.length && a[end].length>1) {variants=variants===''?a[end]:variants+'-'+a[end];end++;}
      var base=a[0]+(script===undefined?'':'-'+script)+(region===undefined?'':'-'+region)+(variants===''?'':'-'+variants);
      return [base,a[0],script,region,variants===''?undefined:variants,invoke(stringSlice,tag,base.length)];
    }
    function setKeyword(tag,key,value) {
      var r=unicodeExtension(tag), tail='', before=tag, after='';
      if(r!==undefined) {
        before=invoke(stringSlice,tag,0,r[0]);after=invoke(stringSlice,tag,r[1]);
        var a=invoke(stringSplit,invoke(stringSlice,tag,r[0]+3,r[1]),'-');
        for(var i=0;i<a.length;) {
          var at=i++, token=a[at];
          if(token.length===2) while(i<a.length && a[i].length>2)i++;
          if(token!==key) for(var j=at;j<i;j++)tail+=(tail===''?'':'-')+a[j];
        }
      } else {
        var x=invoke(stringIndexOf,tag,'-x-');
        if(x>=0){before=invoke(stringSlice,tag,0,x);after=invoke(stringSlice,tag,x);}
      }
      return before+'-u-'+tail+(tail===''?'':'-')+key+(value===''?'':'-'+value)+after;
    }
    function make(tag,options,proto) {
      if(typeof tag!=='string' && !isObject(tag)) throw new TypeErrorCtor('Locale tag must be a string or object');
      var old=slotsOf(tag,LOCALE);tag=old===undefined?ToString(tag):old[0];
      options=CoerceOptionsToObject(options);
      tag=call(OP_CANONICALIZE,tag);
      var a=parseTag(tag);
      var language=GetOption(options,'language','string',undefined,a[1]);
      if(!isAsciiLetters(language,language.length) || !(language.length===2 || language.length===3 || language.length>=5&&language.length<=8))throw new RangeErrorCtor('Invalid language');
      var script=GetOption(options,'script','string',undefined,a[2]);
      if(script!==undefined&&!isAsciiLetters(script,4))throw new RangeErrorCtor('Invalid script');
      var region=GetOption(options,'region','string',undefined,a[3]);
      if(region!==undefined && !(isAsciiLetters(region,2)||region.length===3&&region>='000'&&region<='999'&&isDigit(invoke(charCodeAt,region,0))&&isDigit(invoke(charCodeAt,region,1))&&isDigit(invoke(charCodeAt,region,2))))throw new RangeErrorCtor('Invalid region');
      var variants=GetOption(options,'variants','string',undefined,a[4]);
      if(variants!==undefined) {
        var vv=invoke(stringSplit,variants,'-'),seen=[];
        for(var i=0;i<vv.length;i++) {
          var v=vv[i];
          if(!(v.length>=5&&v.length<=8 || v.length===4&&isDigit(invoke(charCodeAt,v,0))))throw new RangeErrorCtor('Invalid variants');
          for(var j=0;j<v.length;j++){var c=invoke(charCodeAt,v,j)|32;if(!(c>=97&&c<=122||c>=48&&c<=57))throw new RangeErrorCtor('Invalid variants');}
          v=invoke(toLowerCase,v);if(includes(seen,v))throw new RangeErrorCtor('Duplicate variants');append(seen,v);
        }
      }
      tag=language+(script===undefined?'':'-'+script)+(region===undefined?'':'-'+region)+(variants===undefined?'':'-'+variants)+a[5];
      // Get options in the normative order, independently of their key order.
      var ca=GetOption(options,'calendar','string',undefined,undefined);
      if(ca!==undefined&&!isUnicodeType(ca))throw new RangeErrorCtor('Invalid calendar');
      var co=GetOption(options,'collation','string',undefined,undefined);
      if(co!==undefined&&!isUnicodeType(co))throw new RangeErrorCtor('Invalid collation');
      var fw=GetOption(options,'firstDayOfWeek','string',undefined,undefined);
      if(fw!==undefined) { var days=['sun','mon','tue','wed','thu','fri','sat','sun'];if(fw.length===1&&fw>='0'&&fw<='7')fw=days[+fw];if(!isUnicodeType(fw))throw new RangeErrorCtor('Invalid firstDayOfWeek'); }
      var hc=GetOption(options,'hourCycle','string',['h11','h12','h23','h24'],undefined);
      var kf=GetOption(options,'caseFirst','string',['upper','lower','false'],undefined);
      var kn=GetOption(options,'numeric','boolean',undefined,undefined);
      var nu=GetOption(options,'numberingSystem','string',undefined,undefined);
      if(nu!==undefined&&!isUnicodeType(nu))throw new RangeErrorCtor('Invalid numberingSystem');
      var values=[ca,co,fw,hc,kf,kn===undefined?undefined:kn?'true':'false',nu],keys=['ca','co','fw','hc','kf','kn','nu'];
      for(var i=0;i<keys.length;i++)if(values[i]!==undefined)tag=setKeyword(tag,keys[i],invoke(toLowerCase,values[i]));
      tag=call(OP_CANONICALIZE,tag);a=parseTag(tag);
      for(var i=0;i<keys.length;i++) {var value=unicodeKeyword(tag,keys[i]);values[i]=value===undefined?undefined:value===''?'true':value;}
      if(!includes(['h11','h12','h23','h24'],values[3]))values[3]=undefined;
      if(!includes(['upper','lower','false'],values[4]))values[4]=undefined;
      var numeric=unicodeKeyword(tag,'kn');numeric=numeric===''||numeric==='true';
      return init(create(proto),LOCALE,[tag,a[0],a[1],a[2],a[3],a[4],values[0],values[1],values[2],values[3],values[4],numeric,values[6],[null,null,null,null,null,null,null]]);
    }
    var Locale=function Locale(tag) {
      if(new.target===undefined)throw new TypeErrorCtor('Intl.Locale requires new');
      var proto=new.target.prototype;
      return make(tag,arguments[1],isObject(proto)?proto:prototype);
    };
    builtin(Locale,'Locale',true);
    var prototype=create(ObjectCtor.prototype);constructorFor(Locale,prototype,'Intl.Locale',1);
    function info(s,index) {
      var cache=s[13];if(cache[index]!==null)return cache[index];
      var op=index===0?12:index===1?13:index===2?18:index===3?5:index===4?14:index===5?15:16;
      var tag=s[0];
      if(index===3)tag=call(OP_BEST_AVAILABLE,removeUnicodeExtension(tag))||call(OP_DEFAULT_LOCALE);
      var value=call(op,tag);
      if(index===0||index===1||index===4)value=list(value);
      else if(index===6){var fields=invoke(stringSplit,value,';'),days=list(fields[1]);for(var i=0;i<days.length;i++)days[i]=+days[i];value=[+fields[0],days];}
      cache[index]=value;
      return value;
    }
    function list(value) {return value===''?[]:invoke(stringSplit,value,',');}
    var getters=['baseName',1,'language',2,'script',3,'region',4,'variants',5,'calendar',6,'collation',7,'firstDayOfWeek',8,'hourCycle',9,'caseFirst',10,'numeric',11,'numberingSystem',12];
    for(var i=0;i<getters.length;i+=2)(function(name,index){getter(prototype,name,function(){return record(this)[index];});})(getters[i],getters[i+1]);
    function calendars(s){return s[6]===undefined?arrayFromList(info(s,0)):[s[6]];}
    function collations(s){return s[7]===undefined?arrayFromList(info(s,1)):[s[7]];}
    function hours(s){return s[9]===undefined?[info(s,2)]:[s[9]];}
    function numbers(s){return s[12]===undefined?[info(s,3)]:[s[12]];}
    function zones(s){if(s[4]===undefined)return undefined;return arrayFromList(info(s,4));}
    function textInfo(s){var r={};defineProperty(r,'direction',{value:info(s,5),writable:true,enumerable:true,configurable:true});return r;}
    function weekInfo(s){var fields=info(s,6);return {firstDay:fields[0],weekend:arrayFromList(fields[1])};}
    methods(prototype,[
      'toString',({toString(){return record(this)[0];}}).toString,
      'maximize',({maximize(){return make(call(6,record(this)[0]),undefined,prototype);}}).maximize,
      'minimize',({minimize(){return make(call(7,record(this)[0]),undefined,prototype);}}).minimize,
      'getCalendars',({getCalendars(){return calendars(record(this));}}).getCalendars,
      'getCollations',({getCollations(){return collations(record(this));}}).getCollations,
      'getHourCycles',({getHourCycles(){return hours(record(this));}}).getHourCycles,
      'getNumberingSystems',({getNumberingSystems(){return numbers(record(this));}}).getNumberingSystems,
      'getTimeZones',({getTimeZones(){return zones(record(this));}}).getTimeZones,
      'getTextInfo',({getTextInfo(){return textInfo(record(this));}}).getTextInfo,
      'getWeekInfo',({getWeekInfo(){return weekInfo(record(this));}}).getWeekInfo
    ]);
    // Deprecated information getters remain aliases with fresh return objects.
    var aliases=['calendars',calendars,'collations',collations,'hourCycles',hours,'numberingSystems',numbers,'timeZones',zones,'textInfo',textInfo,'weekInfo',weekInfo];
    for(var i=0;i<aliases.length;i+=2)(function(name,fn){getter(prototype,name,function(){return fn(record(this));});})(aliases[i],aliases[i+1]);
    return Locale;
  }


return createLocale();

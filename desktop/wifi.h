#import <Cocoa/Cocoa.h>
#import <Network/Network.h>
#import <Security/Security.h>
#import <CommonCrypto/CommonDigest.h>
#import <arpa/inet.h>

// Only this installation's reference printer. No system trust changes or fallback.
static BOOL localV4(NSString *host){
    struct in_addr a;
    if(!host.length || inet_pton(AF_INET,host.UTF8String,&a)!=1)return NO;
    uint32_t v=ntohl(a.s_addr);
    return (v>>24)==10 || (v>>20)==0xac1 || (v>>16)==0xc0a8;
}
static BOOL matchesPin(NSData *der,NSData *pin) {
    if(!der.length || pin.length!=CC_SHA256_DIGEST_LENGTH)return NO;
    unsigned char hash[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(der.bytes,(CC_LONG)der.length,hash);
    return memcmp(hash,pin.bytes,sizeof(hash))==0;
}
static BOOL validNetwork(NSString *ssid,NSString *key){
    NSUInteger n=[ssid lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
    if(n<1||n>32||[ssid rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location!=NSNotFound)return NO;
    if(key.length<8 || key.length>63)return NO;
    for(NSUInteger i=0;i<key.length;i++){
        unichar c=[key characterAtIndex:i];
        if(c<32 || c>126)return NO;
    }
    return YES;
}
static void appendHex(NSMutableData *out,NSString *text){
    const char digits[]="0123456789abcdef";
    uint8_t bytes[64]={0};
    NSUInteger len=0;
    [text getBytes:bytes maxLength:64 usedLength:&len encoding:NSUTF8StringEncoding options:0 range:NSMakeRange(0,text.length) remainingRange:NULL];
    for(NSUInteger i=0;i<len;i++){
        char pair[]={digits[bytes[i]>>4],digits[bytes[i]&15]};
        [out appendBytes:pair length:2];
    }
    memset_s(bytes,sizeof(bytes),0,sizeof(bytes));
}
static void ascii(NSMutableData *out,NSString *s){
    [out appendData:[s dataUsingEncoding:NSASCIIStringEncoding]];
}
static NSMutableData *profile(NSString *ssid,NSString *key){
    if(!validNetwork(ssid,key))return nil;
    NSMutableData *xml=[NSMutableData dataWithCapacity:1500];
    ascii(xml,@"<?xml version=\"1.0\" encoding=\"UTF-8\"?>"
      "<Profile xmlns=\"http://www.hp.com/schemas/imaging/con/ledm/iomgmt/2008/11/30\" "
      "xmlns:w=\"http://www.hp.com/schemas/imaging/con/wifi/2009/06/26\">"
      "<AdapterProfile><WifiProfile><w:SSID>");
    appendHex(xml,ssid);
    ascii(xml,@"</w:SSID><w:CommunicationMode>infrastructure</w:CommunicationMode>"
       "<w:EncryptionType>WPA_PSK</w:EncryptionType><w:AuthenticationMode>WPA_PSK</w:AuthenticationMode>"
       "<KeyInfo><WpaPassPhraseInfo><w:RsnEncryption>AESOrTKIP</w:RsnEncryption>"
       "<w:RsnAuthorization>autoWPA</w:RsnAuthorization><w:PassPhrase>");
    appendHex(xml,key);
    ascii(xml,@"</w:PassPhrase></WpaPassPhraseInfo></KeyInfo></WifiProfile></AdapterProfile></Profile>");
    return xml;
}
static void wipe(NSMutableData *d){
    if(d.length)memset_s(d.mutableBytes,d.length,0,d.length);
}
static BOOL supportsProfile(NSData *response){
    NSString *xml=[[NSString alloc] initWithData:response encoding:NSUTF8StringEncoding];
    if(!xml || [xml containsString:@"<!DOCTYPE"] || [xml containsString:@"<!ENTITY"])return NO;
    NSXMLDocument *doc=[[NSXMLDocument alloc] initWithXMLString:xml options:NSXMLNodeLoadExternalEntitiesNever error:nil];
    NSString *query=@"//*[local-name()='ResourceNode'][*[local-name()='ResourceLink']/*[local-name()='ResourceURI']='/Wifi0']"
        "//*[local-name()='ResourceNode'][*[local-name()='ResourceLink']/*[local-name()='ResourceURI']='/Profiles']"
        "//*[local-name()='ResourceNode'][*[local-name()='ResourceLink']/*[local-name()='ResourceURI']='/{profile-id}']"
        "/*[local-name()='Methods']//*[local-name()='Verb'][text()='Put']";
    return [doc nodesForXPath:query error:nil].count>0;
}
static NSData *unframe(NSData *bytes){
    NSMutableData *out=[NSMutableData data];
    NSData *crlf=[@"\r\n" dataUsingEncoding:NSASCIIStringEncoding];
    NSUInteger offset=0;
    while(offset<bytes.length){
        NSRange line=[bytes rangeOfData:crlf options:0 range:NSMakeRange(offset,bytes.length-offset)];
        if(line.location==NSNotFound||line.location-offset>8)return nil;
        NSString *number=[[NSString alloc] initWithData:[bytes subdataWithRange:NSMakeRange(offset,line.location-offset)] encoding:NSASCIIStringEncoding];
        NSScanner *reader=[NSScanner scannerWithString:number?:@""];
        unsigned int n=0;
        if(![reader scanHexInt:&n]||!reader.atEnd)return nil;
        offset=NSMaxRange(line);
        if(n==0)return out;
        if(n>65536||offset+n+2>bytes.length)return nil;
        [out appendData:[bytes subdataWithRange:NSMakeRange(offset,n)]];
        offset+=n+2;
    }
    return nil;
}
typedef NS_ENUM(int,PLWifiResult){ PLUnavailable, PLVerified, PLAcknowledged, PLUnknown, PLRejected };
static PLWifiResult interpret(NSData *raw,BOOL writing){
    NSData *boundary=[@"\r\n\r\n" dataUsingEncoding:NSASCIIStringEncoding];
    NSRange end=[raw rangeOfData:boundary options:0 range:NSMakeRange(0,raw.length)];
    PLWifiResult unknown=writing?PLUnknown:PLUnavailable;
    if(end.location==NSNotFound)return unknown;
    NSString *header=[[NSString alloc] initWithData:[raw subdataWithRange:NSMakeRange(0,end.location)] encoding:NSISOLatin1StringEncoding];
    NSArray *parts=[[header componentsSeparatedByString:@"\r\n"].firstObject componentsSeparatedByString:@" "];
    if(parts.count<2||![parts[0] hasPrefix:@"HTTP/1."])return unknown;
    NSInteger code=[parts[1] integerValue];
    if(writing){
        if(code==200||code==201||code==202||code==204)return PLAcknowledged;
        return code>=400&&code<500?PLRejected:PLUnknown;
    }
    if(code!=200)return PLUnavailable;
    NSData *body=[raw subdataWithRange:NSMakeRange(NSMaxRange(end),raw.length-NSMaxRange(end))];
    if([header.lowercaseString containsString:@"transfer-encoding: chunked"])body=unframe(body);
    return body.length&&supportsProfile(body)?PLVerified:PLUnavailable;
}

static NSString *firstValue(NSXMLNode *node,NSArray<NSString*> *names){
    for(NSString *name in names){
        NSArray *found=[node nodesForXPath:[NSString stringWithFormat:@".//*[local-name()='%@']",name] error:nil];
        NSString *v=[[found.firstObject stringValue] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        if(v.length&&v.length<=32)return v;
    }
    return nil;
}
// Barres de 0 à 5, -1 si l'imprimante ne donne rien d'exploitable.
static NSInteger signalBars(NSString *bars,NSString *dbm){
    NSScanner *scan=[NSScanner scannerWithString:bars?:@""];
    NSInteger n=0;
    if([scan scanInteger:&n]&&scan.atEnd&&n>=0&&n<=5)return n;
    scan=[NSScanner scannerWithString:dbm?:@""];
    if([scan scanInteger:&n]&&scan.atEnd&&n<0&&n>-120)return MAX(0,MIN(5,(n+100)/10));
    return -1;
}
static NSString *securityLabel(NSString *raw){
    NSString *s=raw.lowercaseString;
    if(!s.length)return @"";
    if([s containsString:@"wpa3"]||[s containsString:@"sae"])return @"WPA3";
    if([s containsString:@"wpa"])return @"WPA/WPA2";
    if([s containsString:@"wep"])return @"WEP";
    if([s isEqual:@"none"]||[s containsString:@"open"])return @"Ouvert";
    return @"";
}
// Run only on a worker queue. No redirects, retries, cookies, or credential storage.
// Réseaux vus par l'imprimante : nom, signal et sécurité si fournis. L'adresse matérielle (BSSID) n'est jamais lue.
static NSArray<NSDictionary*> *networkEntries(NSData *raw){
    NSRange end=[raw rangeOfData:[@"\r\n\r\n" dataUsingEncoding:NSASCIIStringEncoding] options:0 range:NSMakeRange(0,raw.length)];
    if(end.location==NSNotFound)return @[];
    NSString *h=[[NSString alloc] initWithData:[raw subdataWithRange:NSMakeRange(0,end.location)] encoding:NSISOLatin1StringEncoding];
    if(![h containsString:@" 200 "])return @[];
    NSData *body=[raw subdataWithRange:NSMakeRange(NSMaxRange(end),raw.length-NSMaxRange(end))];
    if([h.lowercaseString containsString:@"transfer-encoding: chunked"])body=unframe(body);
    NSString *xml=body?[[NSString alloc] initWithData:body encoding:NSUTF8StringEncoding]:nil;
    if(!xml||[xml containsString:@"<!DOCTYPE"]||[xml containsString:@"<!ENTITY"])return @[];
    NSXMLDocument *doc=[[NSXMLDocument alloc] initWithXMLString:xml options:NSXMLNodeLoadExternalEntitiesNever error:nil];
    NSMutableArray<NSString*> *order=[NSMutableArray array];
    NSMutableDictionary<NSString*,NSDictionary*> *byName=[NSMutableDictionary dictionary];
    for(NSXMLNode *network in [doc nodesForXPath:@"//*[local-name()='WifiNetwork']" error:nil]){
        NSString *hex=[[[network nodesForXPath:@"*[local-name()='SSID']" error:nil].firstObject stringValue] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        if(!hex.length||hex.length%2||hex.length>64||[hex rangeOfCharacterFromSet:[NSCharacterSet characterSetWithCharactersInString:@"0123456789abcdefABCDEF"].invertedSet].location!=NSNotFound)continue;
        NSMutableData *data=[NSMutableData data];
        for(NSUInteger i=0;i<hex.length;i+=2){
            unsigned int n=0;
            [[NSScanner scannerWithString:[hex substringWithRange:NSMakeRange(i,2)]] scanHexInt:&n];
            uint8_t byte=n;
            [data appendBytes:&byte length:1];
        }
        NSString *name=[[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
        if(!name||!validNetwork(name,@"12345678"))continue;
        NSInteger bars=signalBars(firstValue(network,@[@"SignalStrength"]),firstValue(network,@[@"dBm",@"RSSI"]));
        NSString *security=securityLabel(firstValue(network,@[@"EncryptionType",@"AuthenticationMode",@"SecurityMode"]));
        NSDictionary *previous=byName[name];
        if(!previous)[order addObject:name];
        // Plusieurs points d'accès pour un même nom : garder le meilleur signal.
        if(!security.length&&previous)security=previous[@"security"];
        if(!previous||[previous[@"signal"] integerValue]<bars)byName[name]=@{@"ssid":name,@"signal":@(bars),@"security":security};
    }
    NSMutableArray *list=[NSMutableArray array];
    for(NSString *name in order)[list addObject:byName[name]];
    return list;
}
static NSArray *networkNames(NSData *raw){
    return [networkEntries(raw) valueForKey:@"ssid"];
}
static PLWifiResult transfer(NSString *host,NSData *pin,NSMutableData *payload,NSString *op,NSArray **networks){
    BOOL write=payload!=nil;
    if(!localV4(host)||pin.length!=32||(write&&!payload.length&&![op isEqual:@"POST /Calibration/Session"]))return PLUnavailable;
    dispatch_queue_t q=dispatch_queue_create("PrintLocal.wifi",DISPATCH_QUEUE_SERIAL);
    dispatch_semaphore_t ready=dispatch_semaphore_create(0);
    nw_parameters_t params=nw_parameters_create_secure_tcp(^(nw_protocol_options_t opt){
        sec_protocol_options_t tls=nw_tls_copy_sec_protocol_options(opt);
        sec_protocol_options_set_min_tls_protocol_version(tls,tls_protocol_version_TLSv12);
        sec_protocol_options_append_tls_ciphersuite(tls,tls_ciphersuite_RSA_WITH_AES_256_GCM_SHA384);
        sec_protocol_options_append_tls_ciphersuite(tls,tls_ciphersuite_RSA_WITH_AES_128_GCM_SHA256);
        sec_protocol_options_set_verify_block(tls,^(sec_protocol_metadata_t meta,sec_trust_t trust,sec_protocol_verify_complete_t done){
            SecTrustRef t=sec_trust_copy_ref(trust);
            NSArray *certs=CFBridgingRelease(SecTrustCopyCertificateChain(t));
            NSData *der=certs.count?CFBridgingRelease(SecCertificateCopyData((__bridge SecCertificateRef)certs.firstObject)):nil;
            CFRelease(t);
            done(matchesPin(der,pin));
        },q);
    },NW_PARAMETERS_DEFAULT_CONFIGURATION);
    nw_connection_t conn=nw_connection_create(nw_endpoint_create_host(host.UTF8String,"443"),params);
    nw_connection_set_queue(conn,q);
    __block BOOL connected=NO;
    nw_connection_set_state_changed_handler(conn,^(nw_connection_state_t s,nw_error_t e){
        if(s==nw_connection_state_ready){connected=YES;dispatch_semaphore_signal(ready);}
        if(s==nw_connection_state_failed || s==nw_connection_state_cancelled)dispatch_semaphore_signal(ready);
    });
    nw_connection_start(conn);
    if(dispatch_semaphore_wait(ready,dispatch_time(DISPATCH_TIME_NOW,8*NSEC_PER_SEC))||!connected){
        nw_connection_cancel(conn);return PLUnavailable;
    }

    NSMutableData *request=[NSMutableData dataWithCapacity:2200];
    ascii(request,[NSString stringWithFormat:@"%@ HTTP/1.1\r\nHost: %@\r\nAccept-Encoding: identity\r\nConnection: close\r\nContent-Type: text/xml; charset=utf-8\r\nContent-Length: %lu\r\n\r\n",op,host,(unsigned long)payload.length]);
    if(write)[request appendData:payload];
    dispatch_data_t packet=dispatch_data_create(request.bytes,request.length,q,^{wipe(request);});
    dispatch_semaphore_t sent=dispatch_semaphore_create(0);
    __block BOOL success=NO;
    nw_connection_send(conn,packet,NW_CONNECTION_DEFAULT_MESSAGE_CONTEXT,true,^(nw_error_t err){
        success=err==nil;
        dispatch_semaphore_signal(sent);
    });
    PLWifiResult fail=write?PLUnknown:PLUnavailable;
    if(dispatch_semaphore_wait(sent,dispatch_time(DISPATCH_TIME_NOW,8*NSEC_PER_SEC))||!success){
        nw_connection_cancel(conn);return fail;
    }
    dispatch_time_t deadline=dispatch_time(DISPATCH_TIME_NOW,12*NSEC_PER_SEC);
    NSMutableData *raw=[NSMutableData data];
    while(raw.length<98304){
        dispatch_semaphore_t received=dispatch_semaphore_create(0);
        __block BOOL finished=NO;
        nw_connection_receive(conn,1,16384,^(dispatch_data_t data,nw_content_context_t context,bool complete,nw_error_t err){
            if(data){
                dispatch_data_apply(data,^bool(dispatch_data_t r,size_t off,const void *ptr,size_t length){
                    [raw appendBytes:ptr length:length];return true;
                });
            }
            finished=complete||err!=nil;
            dispatch_semaphore_signal(received);
        });
        if(dispatch_semaphore_wait(received,deadline)){nw_connection_cancel(conn);return fail;}
        if(finished)break;
        if(!write){
            NSRange split=[raw rangeOfData:[@"\r\n\r\n" dataUsingEncoding:NSASCIIStringEncoding] options:0 range:NSMakeRange(0,raw.length)];
            if(split.location!=NSNotFound){
                NSString *head=[[NSString alloc] initWithData:[raw subdataWithRange:NSMakeRange(0,split.location)] encoding:NSISOLatin1StringEncoding];
                if([head.lowercaseString containsString:@"transfer-encoding: chunked"]){
                    if(unframe([raw subdataWithRange:NSMakeRange(NSMaxRange(split),raw.length-NSMaxRange(split))]))break;
                }else{
                    BOOL full=NO;
                    for(NSString *line in [head.lowercaseString componentsSeparatedByString:@"\r\n"]){
                        if([line hasPrefix:@"content-length:"] && [line substringFromIndex:15].integerValue==(NSInteger)(raw.length-NSMaxRange(split)))full=YES;
                    }
                    if(full)break;
                }
            }
        }
        if(write && [raw rangeOfData:[@"\r\n\r\n" dataUsingEncoding:NSASCIIStringEncoding] options:0 range:NSMakeRange(0,raw.length)].location!=NSNotFound)break;
    }
    nw_connection_cancel(conn);
    if(networks){*networks=networkEntries(raw);return PLVerified;}
    return interpret(raw,write);
}
static PLWifiResult exchange(NSString *host,NSData *pin,NSMutableData *payload){
    return transfer(host,pin,payload,payload?@"PUT /IoMgmt/Adapters/Wifi0/Profiles/1":@"GET /IoMgmt/IoMgmtManifest.xml",NULL);
}
static NSURL *pairURL(void){
    NSURL *base=[NSFileManager.defaultManager URLsForDirectory:NSApplicationSupportDirectory inDomains:NSUserDomainMask].firstObject;
    return [[base URLByAppendingPathComponent:@"PrintLocal" isDirectory:YES] URLByAppendingPathComponent:@"paired.plist"];
}
static NSDictionary *loadPair(void){
    NSURL *url=pairURL();
    if(url && [NSFileManager.defaultManager fileExistsAtPath:url.path]){
        return [NSDictionary dictionaryWithContentsOfURL:url] ?: @{};
    }
    NSData *legacy=[NSData dataWithContentsOfFile:[NSBundle.mainBundle pathForResource:@"DeskJet" ofType:@"pin"]];
    return legacy.length==CC_SHA256_DIGEST_LENGTH ? @{@"pin":legacy} : @{};
}
static void writePairDict(NSDictionary *dict){
    NSURL *url=pairURL();
    if(!url)return;
    [NSFileManager.defaultManager createDirectoryAtURL:url.URLByDeletingLastPathComponent withIntermediateDirectories:YES attributes:@{NSFilePosixPermissions:@0700} error:nil];
    NSData *data=[NSPropertyListSerialization dataWithPropertyList:dict format:NSPropertyListBinaryFormat_v1_0 options:0 error:nil];
    if(data && [data writeToURL:url atomically:YES]){
        [NSFileManager.defaultManager setAttributes:@{NSFilePosixPermissions:@0600} ofItemAtPath:url.path error:nil];
    }
}
// Les autres clés (imprimante connue, sel) sont conservées.
static void savePair(NSData *pin,NSString *model){
    NSMutableDictionary *d=[loadPair() mutableCopy];
    if(pin.length==CC_SHA256_DIGEST_LENGTH)d[@"pin"]=pin;
    if(model.length)d[@"model"]=model;
    writePairDict(d);
}
// Imprimante connue : seulement une empreinte salée (identity.h), jamais l'UUID, le nom ou l'adresse.
static NSData *storedSalt(void){
    id s=loadPair()[@"salt"];
    return [s isKindOfClass:NSData.class]&&[s length]==16?s:nil;
}
static NSString *knownPrinter(void){
    id k=loadPair()[@"known"];
    return [k isKindOfClass:NSString.class]&&[k length]==64?k:nil;
}
static void rememberPrinter(NSString *key,NSData *salt){
    if(key.length!=64||salt.length!=16)return;
    NSDictionary *current=loadPair();
    if([current[@"known"] isEqual:key]&&[current[@"salt"] isEqual:salt])return;
    NSMutableDictionary *d=[current mutableCopy];
    d[@"known"]=key;d[@"salt"]=salt;
    writePairDict(d);
}
static void clearPair(void){writePairDict(@{});}
static NSData *activePin(void){
    id p=loadPair()[@"pin"];
    return [p isKindOfClass:NSData.class] && [p length]==CC_SHA256_DIGEST_LENGTH ? p : nil;
}
static NSString *activeModel(void){
    id m=loadPair()[@"model"];
    return [m isKindOfClass:NSString.class] && [m length] ? m : nil;
}
static BOOL fetchCertificate(NSString *host,NSData **outPin,NSString **outHex){
    if(!localV4(host))return NO;
    dispatch_queue_t q=dispatch_queue_create("PrintLocal.cert",DISPATCH_QUEUE_SERIAL);
    dispatch_semaphore_t done=dispatch_semaphore_create(0);
    __block NSData *captured=nil;
    nw_parameters_t params=nw_parameters_create_secure_tcp(^(nw_protocol_options_t opt){
        sec_protocol_options_t tls=nw_tls_copy_sec_protocol_options(opt);
        sec_protocol_options_set_min_tls_protocol_version(tls,tls_protocol_version_TLSv12);
        sec_protocol_options_set_verify_block(tls,^(sec_protocol_metadata_t meta,sec_trust_t trust,sec_protocol_verify_complete_t complete){
            SecTrustRef t=sec_trust_copy_ref(trust);
            NSArray *certs=CFBridgingRelease(SecTrustCopyCertificateChain(t));
            captured=certs.count?CFBridgingRelease(SecCertificateCopyData((__bridge SecCertificateRef)certs.firstObject)):nil;
            CFRelease(t);
            complete(captured.length>0);
        },q);
    },NW_PARAMETERS_DEFAULT_CONFIGURATION);
    nw_connection_t conn=nw_connection_create(nw_endpoint_create_host(host.UTF8String,"443"),params);
    nw_connection_set_queue(conn,q);
    __block BOOL ok=NO;
    nw_connection_set_state_changed_handler(conn,^(nw_connection_state_t s,nw_error_t e){
        if(s==nw_connection_state_ready){ok=YES;dispatch_semaphore_signal(done);}
        if(s==nw_connection_state_failed||s==nw_connection_state_cancelled)dispatch_semaphore_signal(done);
    });
    nw_connection_start(conn);
    dispatch_semaphore_wait(done,dispatch_time(DISPATCH_TIME_NOW,8*NSEC_PER_SEC));
    nw_connection_cancel(conn);
    if(!ok || !captured.length)return NO;
    unsigned char hash[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(captured.bytes,(CC_LONG)captured.length,hash);
    if(outPin)*outPin=[NSData dataWithBytes:hash length:sizeof(hash)];
    if(outHex){
        NSMutableString *s=[NSMutableString stringWithCapacity:96];
        for(int i=0;i<CC_SHA256_DIGEST_LENGTH;i++){
            if(i)[s appendString:@":"];
            [s appendFormat:@"%02X",hash[i]];
        }
        *outHex=s;
    }
    return YES;
}
static void confirmPair(NSWindow *window,NSString *host,NSString *model,void (^done)(NSData *pin)){
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        NSData *pin=nil; NSString *hex=nil;
        BOOL ok=fetchCertificate(host,&pin,&hex);
        dispatch_async(dispatch_get_main_queue(),^{
            if(!ok||pin.length!=CC_SHA256_DIGEST_LENGTH){done(nil);return;}
            NSAlert *a=[NSAlert new];
            a.messageText=@"Appairer cette imprimante ?";
            a.informativeText=[NSString stringWithFormat:@"%@\nAdresse : %@\nEmpreinte SHA-256 :\n%@\n\nVérifiez cette empreinte avant d’enregistrer l’appairage local.",model.length?model:@"Imprimante locale",host,hex];
            [a addButtonWithTitle:@"Annuler"];
            [a addButtonWithTitle:@"Appairer"];
            [a beginSheetModalForWindow:window completionHandler:^(NSModalResponse choice){
                if(choice!=NSAlertSecondButtonReturn){done(nil);return;}
                savePair(pin,model);
                done(pin);
            }];
        });
    });
}

// Reconnaissance de l'imprimante (sens B) et décision du sens A, sans effet de bord.
// Testé par tests/detection.m. Voir docs/spec-detection-wifi.md.
#import <Foundation/Foundation.h>
#import <CommonCrypto/CommonDigest.h>
#import <arpa/inet.h>

// Forme canonique d'un UUID (IPP printer-uuid ou clé Bonjour UUID), nil si invalide.
// Même règle que clean_uuid dans experiments/probe.rs.
static NSString *cleanUUID(NSString *raw){
    NSString *s=[[raw stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] lowercaseString];
    if([s hasPrefix:@"urn:uuid:"])s=[s substringFromIndex:9];
    if(!s.length||s.length>36)return nil;
    NSUInteger hex=0;
    for(NSUInteger i=0;i<s.length;i++){
        unichar c=[s characterAtIndex:i];
        if(c=='-')continue;
        if(!((c>='0'&&c<='9')||(c>='a'&&c<='f')))return nil;
        hex++;
    }
    return hex==32?s:nil;
}

// Empreinte SHA-256 salée d'un identifiant. Seule cette empreinte est conservée ou comparée.
static NSString *identityHash(NSData *salt,NSString *kind,NSString *value){
    if(salt.length<16||!value.length)return nil;
    NSMutableData *input=[salt mutableCopy];
    [input appendData:[[NSString stringWithFormat:@"%@:%@",kind,value] dataUsingEncoding:NSUTF8StringEncoding]];
    unsigned char hash[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(input.bytes,(CC_LONG)input.length,hash);
    memset_s(input.mutableBytes,input.length,0,input.length);
    NSMutableString *hex=[NSMutableString stringWithCapacity:64];
    for(int i=0;i<CC_SHA256_DIGEST_LENGTH;i++)[hex appendFormat:@"%02x",hash[i]];
    return hex;
}

// Clés d'une imprimante, de la plus sûre à la plus approximative : UUID, nom de service, modèle.
static NSArray<NSString*> *identityKeys(NSData *salt,NSString *uuid,NSString *service,NSString *model){
    NSMutableArray *keys=[NSMutableArray array];
    NSString *u=identityHash(salt,@"uuid",cleanUUID(uuid));
    NSString *n=identityHash(salt,@"service",service);
    NSString *m=identityHash(salt,@"model",model);
    for(NSString *k in @[u?:@"",n?:@"",m?:@""])if(k.length)[keys addObject:k];
    return keys;
}

// Retire l'identifiant des capacités avant tout envoi à la page. Renvoie l'UUID trouvé.
static NSString *stripIdentity(NSString *caps,NSString **uuid){
    NSMutableArray *kept=[NSMutableArray array];
    NSString *found=nil;
    for(NSString *item in [caps componentsSeparatedByString:@","]){
        if([item hasPrefix:@"uuid="]){found=cleanUUID([item substringFromIndex:5])?:found;continue;}
        [kept addObject:item];
    }
    if(uuid)*uuid=found;
    return [kept componentsJoinedByString:@","];
}

// Rang de l'imprimante à lire : choix de l'utilisateur, sinon imprimante connue, sinon la première.
// keys : pour chaque imprimante annoncée, ses clés (identityKeys).
static NSInteger chooseIndex(NSArray<NSArray<NSString*>*> *keys,NSString *chosen,NSString *known){
    for(NSString *wanted in @[chosen?:@"",known?:@""]){
        if(!wanted.length)continue;
        for(NSUInteger i=0;i<keys.count;i++)if([keys[i] containsObject:wanted])return (NSInteger)i;
    }
    return 0;
}

// Plages Wi-Fi Direct HP connues. Renvoie le préfixe « a.b.c. » si l'adresse du Mac y est.
static NSString *hpDirectPrefix(NSString *ip){
    struct in_addr a;
    if(!ip.length||inet_pton(AF_INET,ip.UTF8String,&a)!=1)return nil;
    uint32_t v=ntohl(a.s_addr);
    if((v&255)<2||(v&255)==255)return nil;
    if((v>>8)==0xc0a8df)return @"192.168.223.";
    if((v>>8)==0xc0a86f)return @"192.168.111.";
    return nil;
}

// Sens A. routers : passerelles IPv4 du Mac. locals : adresses IPv4 du Mac. announced : IP des imprimantes Bonjour.
// confirmed=YES : la passerelle s'annonce comme imprimante, aucune requête nécessaire.
// confirmed=NO : le Mac est dans une plage HP ; la passerelle doit encore répondre en IPP.
static NSDictionary *directDecision(NSArray<NSString*> *routers,NSArray<NSString*> *locals,NSArray<NSString*> *announced){
    for(NSString *r in routers)if([announced containsObject:r])return @{@"gateway":r,@"confirmed":@YES};
    for(NSString *ip in locals){
        NSString *prefix=hpDirectPrefix(ip);
        if(!prefix)continue;
        NSString *gw=[prefix stringByAppendingString:@"1"];
        for(NSString *r in routers)if([r hasPrefix:prefix]){gw=r;break;}
        if([gw isEqual:ip])continue;
        return @{@"gateway":gw,@"confirmed":@NO};
    }
    return nil;
}

// Sortie de « networksetup -listpreferredwirelessnetworks » : noms en mémoire seulement.
static NSSet<NSString*> *parsePreferred(NSString *output){
    NSMutableSet *names=[NSMutableSet set];
    NSArray *lines=[output componentsSeparatedByString:@"\n"];
    for(NSUInteger i=1;i<lines.count;i++){
        NSString *line=lines[i];
        if(![line hasPrefix:@"\t"])continue;
        NSString *name=[line substringFromIndex:1];
        if(name.length)[names addObject:name];
    }
    return names;
}

// Réseaux vus par l'imprimante : réseaux préférés du Mac d'abord, puis signal décroissant, puis nom.
static NSArray<NSDictionary*> *orderNetworks(NSArray<NSDictionary*> *list,NSSet<NSString*> *preferred){
    NSMutableArray *out=[NSMutableArray array];
    for(NSDictionary *n in list){
        NSMutableDictionary *d=[n mutableCopy];
        d[@"preferred"]=@([preferred containsObject:n[@"ssid"]]);
        [out addObject:d];
    }
    [out sortUsingComparator:^NSComparisonResult(NSDictionary *a,NSDictionary *b){
        if([a[@"preferred"] boolValue]!=[b[@"preferred"] boolValue])return [a[@"preferred"] boolValue]?NSOrderedAscending:NSOrderedDescending;
        NSInteger sa=[a[@"signal"] integerValue],sb=[b[@"signal"] integerValue];
        if(sa!=sb)return sa>sb?NSOrderedAscending:NSOrderedDescending;
        return [a[@"ssid"] localizedStandardCompare:b[@"ssid"]];
    }];
    return out;
}

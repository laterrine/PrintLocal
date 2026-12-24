#import <ifaddrs.h>
#import <SystemConfiguration/SystemConfiguration.h>

#import "identity.h"

// Adresses IPv4 du Mac sur ses interfaces en* (Wi-Fi, Ethernet).
static NSArray<NSString*> *localAddresses(void){
    struct ifaddrs *list=NULL;
    if(getifaddrs(&list))return @[];
    NSMutableArray *out=[NSMutableArray array];
    for(struct ifaddrs *i=list;i;i=i->ifa_next){
        if(!i->ifa_addr||i->ifa_addr->sa_family!=AF_INET||strncmp(i->ifa_name,"en",2))continue;
        char buf[INET_ADDRSTRLEN];
        if(inet_ntop(AF_INET,&((struct sockaddr_in*)i->ifa_addr)->sin_addr,buf,sizeof buf))[out addObject:@(buf)];
    }
    freeifaddrs(list);
    return out;
}

// Passerelles IPv4 lues dans la configuration système, sans aucune requête réseau.
static NSArray<NSString*> *systemRouters(SCDynamicStoreRef store){
    NSMutableArray *out=[NSMutableArray array];
    if(!store)return out;
    NSDictionary *found=CFBridgingRelease(SCDynamicStoreCopyMultiple(store,NULL,(__bridge CFArrayRef)@[@"State:/Network/Service/.*/IPv4"]));
    for(NSDictionary *v in found.allValues){
        if(![v isKindOfClass:NSDictionary.class])continue;
        NSString *r=v[@"Router"];
        if([r isKindOfClass:NSString.class]&&localV4(r)&&![out containsObject:r])[out addObject:r];
    }
    return out;
}

static NSString *normalizeServicePath(NSString *raw,NSString *fallback){
    if(!raw.length)return fallback;
    NSString *s=[raw stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
    if(!s.length)return fallback;
    if(![s hasPrefix:@"/"])s=[@"/" stringByAppendingString:s];
    if(s.length>128 || [s rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location!=NSNotFound)return fallback;
    if([s containsString:@".."]||[s containsString:@"?"])return fallback;
    return s;
}

static NSDictionary<NSString*,NSString*> *txtValues(NSNetService *service){
    NSData *raw=service.TXTRecordData;
    if(!raw.length)return @{};
    NSDictionary<NSString*,NSData*> *dict=[NSNetService dictionaryFromTXTRecordData:raw];
    NSMutableDictionary<NSString*,NSString*> *out=[NSMutableDictionary dictionary];
    for(NSString *k in dict){
        NSString *v=[[NSString alloc] initWithData:dict[k] encoding:NSUTF8StringEncoding];
        if(v)out[k.lowercaseString]=v;
    }
    return out;
}

static NSString *firstLocalV4(NSNetService *service){
    for(NSData *data in service.addresses){
        if(data.length<sizeof(struct sockaddr_in))continue;
        const struct sockaddr_in *a=data.bytes;
        if(a->sin_family!=AF_INET)continue;
        char buf[INET_ADDRSTRLEN];
        if(!inet_ntop(AF_INET,&a->sin_addr,buf,sizeof buf))continue;
        NSString *ip=[NSString stringWithUTF8String:buf];
        if(localV4(ip))return ip;
    }
    return nil;
}

// Listen for changes on IPP, eSCL, and Wi-Fi Direct interfaces.
@interface PLDiscovery : NSObject <NSNetServiceBrowserDelegate,NSNetServiceDelegate>
@property NSNetServiceBrowser *browser;
@property NSNetServiceBrowser *scanBrowser;
@property NSMutableDictionary<NSString*,NSNetService*> *services;
@property NSMutableDictionary<NSString*,NSNetService*> *scanServices;
-(NSArray<NSDictionary*>*)printers;
-(NSArray<NSString*>*)routers;
@property (copy) void (^changed)(BOOL network);
@property SCDynamicStoreRef store;
@end

static void addressesChanged(SCDynamicStoreRef store,CFArrayRef keys,void *context){
    PLDiscovery *watch=(__bridge PLDiscovery *)context;
    for(NSNetService *s in watch.services.allValues)[s resolveWithTimeout:5];
    for(NSNetService *s in watch.scanServices.allValues)[s resolveWithTimeout:5];
    watch.changed(YES);
}
@implementation PLDiscovery
-(instancetype)initWithChange:(void (^)(BOOL network))change {
    if(!(self=[super init]))return nil;
    self.changed=change;
    self.services=[NSMutableDictionary dictionary];
    self.scanServices=[NSMutableDictionary dictionary];
    self.browser=[NSNetServiceBrowser new];
    self.browser.delegate=self;
    [self.browser searchForServicesOfType:@"_ipp._tcp." inDomain:@"local."];
    self.scanBrowser=[NSNetServiceBrowser new];
    self.scanBrowser.delegate=self;
    [self.scanBrowser searchForServicesOfType:@"_uscan._tcp." inDomain:@"local."];
    SCDynamicStoreContext ctx={0,(__bridge void*)self,NULL,NULL,NULL};
    _store=SCDynamicStoreCreate(NULL,CFSTR("PrintLocal"),addressesChanged,&ctx);
    if(_store){
        SCDynamicStoreSetNotificationKeys(_store,NULL,(__bridge CFArrayRef)@[@"State:/Network/Interface/.*/IPv4",@"State:/Network/Service/.*/IPv4"]);
        SCDynamicStoreSetDispatchQueue(_store,dispatch_get_main_queue());
    }
    return self;
}
-(void)netServiceBrowser:(NSNetServiceBrowser*)browser didFindService:(NSNetService*)item moreComing:(BOOL)more{
    NSMutableDictionary<NSString*,NSNetService*> *map=(browser==self.scanBrowser)?self.scanServices:self.services;
    map[item.name]=item;
    item.delegate=self;
    [item resolveWithTimeout:5];
}
-(void)netServiceBrowser:(NSNetServiceBrowser*)browser didRemoveService:(NSNetService*)item moreComing:(BOOL)more{
    NSMutableDictionary<NSString*,NSNetService*> *map=(browser==self.scanBrowser)?self.scanServices:self.services;
    if(!map[item.name])return;
    [map[item.name] stop];
    [map removeObjectForKey:item.name];
    self.changed(NO);
}
-(void)netServiceDidResolveAddress:(NSNetService*)service {self.changed(NO);}
-(void)netService:(NSNetService*)sender didUpdateTXTRecordData:(NSData*)data {self.changed(NO);}
-(NSArray<NSDictionary*>*)printers {
    NSMutableDictionary<NSString*,NSDictionary*> *scansByIP=[NSMutableDictionary dictionary];
    for(NSString *name in self.scanServices){
        NSNetService *s=self.scanServices[name];
        if(s.port<=0)continue;
        NSString *ip=firstLocalV4(s);
        if(!ip)continue;
        NSDictionary *txt=txtValues(s);
        NSString *rs=normalizeServicePath(txt[@"rs"],@"/eSCL");
        scansByIP[ip]=@{@"port":@(s.port),@"path":rs};
    }
    NSMutableArray *list=[NSMutableArray array];
    NSMutableSet *seen=[NSMutableSet set];
    NSArray *names=[self.services.allKeys sortedArrayUsingSelector:@selector(localizedStandardCompare:)];
    for(NSString *name in names){
        NSNetService *service=self.services[name];
        if(service.port<=0)continue;
        NSString *ip=firstLocalV4(service);
        if(!ip||[seen containsObject:ip])continue;
        [seen addObject:ip];
        NSDictionary *txt=txtValues(service);
        NSString *rp=normalizeServicePath(txt[@"rp"],@"/ipp/print");
        NSDictionary *scan=scansByIP[ip];
        NSNumber *scanPort=scan?scan[@"port"]:@(80);
        NSString *scanPath=scan?scan[@"path"]:@"/eSCL";
        // Identité : réservée à l'hôte, jamais transmise à la page.
        NSString *uuid=cleanUUID(txt[@"uuid"])?:@"";
        NSString *model=txt[@"ty"]?:@"";
        if(model.length>80||[model rangeOfCharacterFromSet:NSCharacterSet.controlCharacterSet].location!=NSNotFound)model=@"";
        NSString *admin=txt[@"adminurl"]?:@"";
        if(![admin hasPrefix:@"http://"]&&![admin hasPrefix:@"https://"])admin=@"";
        [list addObject:@{
            @"name":name,
            @"ip":ip,
            @"port":@(service.port),
            @"rp":rp,
            @"scanPort":scanPort,
            @"scanPath":scanPath,
            @"adminurl":admin,
            @"uuid":uuid,
            @"model":model
        }];
    }
    return list;
}
-(NSArray<NSString*>*)routers {return systemRouters(self.store);}
-(void)dealloc {
    [_browser stop];
    [_scanBrowser stop];
    if(_store){SCDynamicStoreSetDispatchQueue(_store,NULL);CFRelease(_store);}
}
@end

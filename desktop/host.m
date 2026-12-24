#import <Cocoa/Cocoa.h>
#import <WebKit/WebKit.h>
#import "jobs.h"
#import "wifi-panel.h"
#import "discovery.h"
#import "drop.h"

@interface Host : NSObject <NSApplicationDelegate,WKScriptMessageHandler,NSWindowDelegate>
@property NSWindow *window;
@property PrintView *view;
@property BOOL reading;
@property BOOL gray;
@property BOOL busy;
@property PLJobs *jobs;
@property PLWifi *wifi;
@property PLDiscovery *discovery;
@property NSString *wifiTarget;
@property NSString *manualIP;
@property NSString *adminURL;
// Imprimante choisie, mémorisée par empreinte d'identifiant (identity.h) et non par position.
@property NSString *selectedKey;
@property NSArray<NSString*> *shownPrinters;
// Sel de session tant qu'aucune imprimante n'est mémorisée dans paired.plist.
@property NSData *sessionSalt;
// Clés de l'imprimante lue en dernier, de la plus sûre à la plus approximative.
@property NSArray<NSString*> *currentKeys;
@property BOOL rememberNext;
// Signal de secours du sens A : passerelle d'une plage HP confirmée ou écartée par une lecture IPP, jusqu'au prochain changement de réseau.
@property NSString *fallbackAccepted;
@property NSString *fallbackRejected;
// Réseaux vus par l'imprimante, en mémoire seulement, pour retrouver le nom choisi dans la page.
@property NSArray<NSDictionary*> *networkList;
// Lecture complète (capacités scanner, calibrage) au plus toutes les 5 minutes.
@property NSDate *lastFull;
@property NSString *lastFullIP;
@property NSString *cachedScan;
@property BOOL cachedAlign;
@property NSString *printerSignature;
@property BOOL networkChanged;
@end

// Lecture du tableau de bord par le Reader. Renvoie « offline » en cas d'échec.
static NSString *readDashboard(NSString *ip,NSInteger ippPort,NSString *ippPath,NSInteger esclPort,NSString *esclPath,BOOL light,NSString *expectedModel){
    if(!localV4(ip))return @"offline";
    NSTask *task=[NSTask new];
    task.executableURL=[NSBundle.mainBundle.executableURL.URLByDeletingLastPathComponent URLByAppendingPathComponent:@"Reader"];
    NSPipe *pipe=[NSPipe pipe];
    task.standardOutput=pipe;
    task.standardError=[NSFileHandle fileHandleWithNullDevice];
    NSMutableDictionary *env=[NSProcessInfo.processInfo.environment mutableCopy];
    env[@"PRINTLOCAL_IPP_PORT"]=[NSString stringWithFormat:@"%ld",(long)ippPort];
    env[@"PRINTLOCAL_IPP_PATH"]=ippPath;
    env[@"PRINTLOCAL_ESCL_PORT"]=[NSString stringWithFormat:@"%ld",(long)esclPort];
    env[@"PRINTLOCAL_ESCL_PATH"]=esclPath;
    if(light)env[@"PRINTLOCAL_LIGHT"]=@"1";
    task.environment=env;
    task.arguments=expectedModel.length?@[@"dashboard",ip,expectedModel]:@[@"dashboard",ip];
    if(![task launchAndReturnError:nil])return @"offline";
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,22*NSEC_PER_SEC),dispatch_get_global_queue(QOS_CLASS_UTILITY,0),^{
        if(task.running)[task terminate];
    });
    NSData *out=pipe.fileHandleForReading.readDataToEndOfFile;
    [task waitUntilExit];
    if(task.terminationStatus!=0)return @"offline";
    return [[NSString alloc] initWithData:out encoding:NSUTF8StringEncoding] ?: @"offline";
}

static NSString *runTool(NSString *path,NSArray *args){
    NSTask *task=[NSTask new];
    task.executableURL=[NSURL fileURLWithPath:path];
    task.arguments=args;
    NSPipe *pipe=[NSPipe pipe];
    task.standardOutput=pipe;
    task.standardError=[NSFileHandle fileHandleWithNullDevice];
    if(![task launchAndReturnError:nil])return @"";
    NSData *out=[pipe.fileHandleForReading readDataToEndOfFile];
    [task waitUntilExit];
    return [[NSString alloc] initWithData:out encoding:NSUTF8StringEncoding]?:@"";
}

// Réseaux préférés du Mac, au mieux, sans autorisation de localisation. En mémoire seulement.
static NSSet<NSString*> *preferredNetworks(void){
    NSString *ports=runTool(@"/usr/sbin/networksetup",@[@"-listallhardwareports"]);
    NSString *device=nil;
    NSArray *lines=[ports componentsSeparatedByString:@"\n"];
    for(NSUInteger i=0;i+1<lines.count;i++){
        if([lines[i] isEqual:@"Hardware Port: Wi-Fi"]&&[lines[i+1] hasPrefix:@"Device: "]){device=[lines[i+1] substringFromIndex:8];break;}
    }
    if(!device.length||device.length>8)return [NSSet set];
    return parsePreferred(runTool(@"/usr/sbin/networksetup",@[@"-listpreferredwirelessnetworks",device]));
}

@implementation Host
-(NSData*)salt {return storedSalt()?:self.sessionSalt;}
// Mémorise l'imprimante courante après une action de l'utilisateur (choix, appairage, travail réussi, configuration Wi-Fi).
-(void)rememberCurrent {
#ifndef CHECK_UI
    NSString *key=self.currentKeys.firstObject;
    if(key)rememberPrinter(key,[self salt]);
#endif
}
-(void)configureWifi:(NSString*)prefill {
    self.busy=YES;
    self.wifi=[PLWifi new];
    self.wifi.window=self.window;
    self.wifi.model=self.jobs.model;
    self.wifi.prefill=prefill;
    __weak Host *weakSelf=self;
    self.wifi.paired=^{[weakSelf rememberCurrent];};
    self.wifi.finish=^(NSString *text,BOOL changed){
        Host *owner=weakSelf;
        // Mémorisée avant la bascule : le retour sur le réseau local la reconnaît (Transition).
        if(changed){[owner rememberCurrent];owner.jobs.target=nil;owner.wifiTarget=nil;}
        owner.busy=NO;
        owner.wifi=nil;
        // identified : une empreinte a pu être mémorisée ; sinon la Transition accepte toute imprimante qui répond.
        [owner.jobs event:@{@"wifi":text,@"changed":@(changed),@"identified":@(owner.currentKeys.count>0)}];
    };
    [self.wifi begin:self.wifiTarget];
}
-(void)listNetworks:(BOOL)pair {
    self.busy=YES;
    self.networkList=nil;
    self.wifi=[PLWifi new];
    self.wifi.window=self.window;
    self.wifi.model=self.jobs.model;
    __weak Host *weakSelf=self;
    self.wifi.paired=^{[weakSelf rememberCurrent];};
    [self.wifi list:self.wifiTarget pair:pair done:^(NSArray<NSDictionary*> *entries,NSString *error){
        Host *owner=weakSelf;
        if(!entries){
            owner.busy=NO;owner.wifi=nil;
            [owner.jobs event:@{@"networks":@[],@"netError":error?:@"",@"paired":@(activePin().length==32)}];
            return;
        }
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
            NSArray *ordered=orderNetworks(entries,preferredNetworks());
            dispatch_async(dispatch_get_main_queue(),^{
                owner.busy=NO;owner.wifi=nil;
                owner.networkList=ordered;
                [owner.jobs event:@{@"networks":ordered,@"netError":ordered.count?@"":@"Aucun réseau détecté par l’imprimante.",@"paired":@YES}];
            });
        });
    }];
}
- (BOOL)windowShouldClose:(NSWindow*)sender { if(self.jobs.active||self.wifi)NSBeep(); return !self.jobs.active&&!self.wifi; }
- (NSApplicationTerminateReply)applicationShouldTerminate:(NSApplication *)app {
    if(self.jobs.active||self.wifi){[self.window makeKeyAndOrderFront:nil];NSBeep();return NSTerminateCancel;}
    return NSTerminateNow;
}
- (BOOL)applicationShouldTerminateAfterLastWindowClosed:(NSApplication *)app {return YES;}
- (void)applicationDidFinishLaunching:(NSNotification *)note {
    signal(SIGPIPE,SIG_IGN);
    NSMenu *bar=[NSMenu new];
    NSMenuItem *appItem=[NSMenuItem new];
    [bar addItem:appItem];
    NSMenu *menu=[NSMenu new];
    [menu addItemWithTitle:@"Masquer PrintLocal" action:@selector(hide:) keyEquivalent:@"h"];
    [menu addItemWithTitle:@"Quitter PrintLocal" action:@selector(terminate:) keyEquivalent:@"q"];
    appItem.submenu=menu;
    NSMenuItem *editItem=[NSMenuItem new];
    [bar addItem:editItem];
    NSMenu *edit=[[NSMenu alloc] initWithTitle:@"Édition"];
    [edit addItemWithTitle:@"Copier" action:@selector(copy:) keyEquivalent:@"c"];
    [edit addItemWithTitle:@"Coller" action:@selector(paste:) keyEquivalent:@"v"];
    [edit addItemWithTitle:@"Tout sélectionner" action:@selector(selectAll:) keyEquivalent:@"a"];
    editItem.submenu=edit;
    NSApp.mainMenu=bar;
    NSRect rect=NSMakeRect(0,0,1080,728);
    self.window=[[NSWindow alloc] initWithContentRect:rect styleMask:
        NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskResizable|NSWindowStyleMaskMiniaturizable
        backing:NSBackingStoreBuffered defer:NO];
    self.window.releasedWhenClosed=NO;
    self.window.delegate=self;
    self.window.contentMinSize=NSMakeSize(750,550);
    self.window.title=@"PrintLocal";
    WKWebViewConfiguration *config=[WKWebViewConfiguration new];
    config.websiteDataStore=WKWebsiteDataStore.nonPersistentDataStore;
    [config.userContentController addScriptMessageHandler:self name:@"refresh"];
    self.view=[[PrintView alloc] initWithFrame:rect configuration:config];
    self.window.contentView=self.view;
    self.jobs=[PLJobs new];
    self.jobs.view=self.view;
    self.jobs.window=self.window;
    NSMutableData *salt=[NSMutableData dataWithLength:16];
    if(SecRandomCopyBytes(kSecRandomDefault,16,salt.mutableBytes)!=errSecSuccess)arc4random_buf(salt.mutableBytes,16);
    self.sessionSalt=salt;
    __weak Host *me=self;
    self.jobs.succeeded=^{[me rememberCurrent];};
    [self.view registerForDraggedTypes:@[NSPasteboardTypeFileURL]];
    __weak Host *app=self;
    self.view.importFiles=^(NSArray *files){
        if(!app.busy)[app.jobs importFiles:files gray:app.gray append:YES];
    };
    NSString *html=[NSString stringWithContentsOfFile:[NSBundle.mainBundle pathForResource:@"index" ofType:@"html"]
        encoding:NSUTF8StringEncoding error:nil];
    [self.view loadHTMLString:html baseURL:nil];
    [self.window center];
    [self.window makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
#ifndef CHECK_UI
    __weak Host *owner=self;
    self.discovery=[[PLDiscovery alloc] initWithChange:^(BOOL network){
        // Bonjour renvoie souvent les mêmes données : n'actualiser que si la liste change.
        NSString *signature=[owner.discovery.printers description];
        if(!network && [signature isEqual:owner.printerSignature])return;
        owner.printerSignature=signature;
        if(network){owner.lastFullIP=nil;owner.networkChanged=YES;owner.fallbackAccepted=owner.fallbackRejected=nil;}
        [NSObject cancelPreviousPerformRequestsWithTarget:owner selector:@selector(rescan) object:nil];
        [owner performSelector:@selector(rescan) withObject:nil afterDelay:1];
    }];
#endif
}
// La page diffère elle-même la lecture si une tâche est en cours.
- (void)rescan {
    NSString *script=self.networkChanged?@"networkChanged()":@"refresh(true)";
    self.networkChanged=NO;
    [self.view evaluateJavaScript:script completionHandler:nil];
}
- (void)openEWS {
    NSString *ip=self.jobs.target;
    if(!localV4(ip))return;
    NSURL *url=self.adminURL.length?[NSURL URLWithString:self.adminURL]:[NSURL URLWithString:[NSString stringWithFormat:@"http://%@/",ip]];
    if(!url || (![url.scheme isEqual:@"http"] && ![url.scheme isEqual:@"https"]))return;
    if(![url.host isEqualToString:ip] && !localV4(url.host))return;
    NSAlert *a=[NSAlert new];
    a.messageText=@"Ouvrir la page web de l’imprimante ?";
    a.informativeText=[NSString stringWithFormat:@"Adresse locale : %@",url.absoluteString];
    [a addButtonWithTitle:@"Annuler"];
    [a addButtonWithTitle:@"Ouvrir"];
    [a beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse choice){
        if(choice==NSAlertSecondButtonReturn)[NSWorkspace.sharedWorkspace openURL:url];
    }];
}
- (void)userContentController:(WKUserContentController *)controller didReceiveScriptMessage:(WKScriptMessage *)msg {
    if(!msg.frameInfo.mainFrame)return;
    if([msg.body isKindOfClass:NSDictionary.class]){
        if([msg.body[@"action"] isEqual:@"drop"]){
            self.view.acceptsFiles=[msg.body[@"enabled"] boolValue];
            self.gray=[msg.body[@"gray"] boolValue];
            return;
        }
        if([msg.body[@"action"] isEqual:@"printer"]){
            NSInteger index=[msg.body[@"index"] integerValue];
            self.selectedKey=index>=0&&index<(NSInteger)self.shownPrinters.count?self.shownPrinters[index]:nil;
            self.manualIP=nil;
            self.rememberNext=self.selectedKey!=nil;
            [self.view evaluateJavaScript:@"refresh(true)" completionHandler:nil];
            return;
        }
        if([msg.body[@"action"] isEqual:@"manualIp"]){
            NSString *raw=[msg.body[@"ip"] isKindOfClass:NSString.class]?[msg.body[@"ip"] stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet]:@"";
            if(!raw.length){self.manualIP=nil;[self.view evaluateJavaScript:@"refresh(true)" completionHandler:nil];return;}
            if(localV4(raw)){self.manualIP=raw;self.rememberNext=YES;[self.view evaluateJavaScript:@"refresh(true)" completionHandler:nil];}
            else {[self.jobs event:@{@"message":@"Adresse IPv4 privée invalide."}];}
            return;
        }
        if([msg.body[@"action"] isEqual:@"openEWS"]){[self openEWS];return;}
        if([msg.body[@"action"] isEqual:@"networks"]){
            if(self.jobs.active||self.busy)return;
            [self listNetworks:[msg.body[@"pair"] boolValue]];
            return;
        }
        if([msg.body[@"action"] isEqual:@"wifiPick"]){
            if(self.jobs.active||self.busy)return;
            NSInteger index=[msg.body[@"index"] integerValue];
            NSString *ssid=index>=0&&index<(NSInteger)self.networkList.count?self.networkList[index][@"ssid"]:nil;
            if(ssid)[self configureWifi:ssid];
            return;
        }
        if([msg.body[@"action"] isEqual:@"unpair"]){
            clearPair();
            self.jobs.model=nil;
            [self.view evaluateJavaScript:@"refresh(true)" completionHandler:nil];
            return;
        }
        if(!self.busy || [msg.body[@"action"] isEqual:@"cancel"])[self.jobs handle:msg.body];
        return;
    }
    if(self.jobs.active||self.busy){
        if([msg.body hasPrefix:@"read"])[self.view evaluateJavaScript:@"endRefresh(true)" completionHandler:nil];
        return;
    }
    if([msg.body isEqual:@"wifi-config"]){[self configureWifi:nil];return;}
    if(![msg.body isKindOfClass:NSString.class]||![msg.body hasPrefix:@"read"]||self.reading)return;
    NSArray<NSDictionary*> *printers=self.discovery.printers;
    NSArray<NSString*> *routers=self.discovery.routers;
    NSString *chosen=self.selectedKey;
    NSString *manual=self.manualIP;
    NSString *fullIP=self.lastFullIP;
    NSString *accepted=self.fallbackAccepted, *rejected=self.fallbackRejected;
    NSData *salt=[self salt];
    NSString *known=knownPrinter();
    BOOL wantFull=[msg.body isEqual:@"read-full"]||!self.lastFull||-self.lastFull.timeIntervalSinceNow>300;
    self.reading=YES;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        NSData *pin=activePin();
        NSString *expectedModel=activeModel();
        NSMutableArray<NSArray<NSString*>*> *keys=[NSMutableArray array];
        for(NSDictionary *p in printers)[keys addObject:identityKeys(salt,p[@"uuid"],p[@"name"],p[@"model"])];
        NSString *gw=nil, *hint=nil, *fallback=nil;
        BOOL direct=NO;
        NSString *ip=nil;
        NSInteger ippPort=631;
        NSString *ippPath=@"/ipp/print";
        NSInteger esclPort=80;
        NSString *esclPath=@"/eSCL";
        NSString *adminURL=@"";
        NSDictionary *entry=nil;
        NSInteger activeIdx=0;
        NSString *answer=@"offline";
        BOOL full=YES;
#ifdef CHECK_UI
        answer=@"ok|model=HP DeskJet 2600 series,fw=TJP1FN1845AR,uuid=0a1b2c3d-0000-1000-8000-00aabbccddee,v=image/jpeg,v=color,v=monochrome,v=one-sided|v=image/jpeg,v=rgb24,v=grayscale8,x=300,y=300|60|60|127.0.0.1";
#else
        NSArray *announced=[printers valueForKey:@"ip"]?:@[];
        NSDictionary *decision=nil;
        // Une IP saisie qui est la passerelle du Mac désigne explicitement l'imprimante du sens A.
        if(localV4(manual)&&[routers containsObject:manual])decision=@{@"gateway":manual,@"confirmed":@YES};
        else if(!localV4(manual))decision=directDecision(routers,localAddresses(),announced);
        NSString *candidate=decision[@"gateway"];
        BOOL probe=decision&&![decision[@"confirmed"] boolValue]&&![candidate isEqual:accepted];
        if(probe&&[candidate isEqual:rejected]){decision=nil;hint=candidate;probe=NO;}
        if(decision){
            direct=YES;gw=ip=candidate;
            NSUInteger at=[announced indexOfObject:gw];
            if(at!=NSNotFound){entry=printers[at];activeIdx=(NSInteger)at;}
        }else if(localV4(manual)){
            ip=manual;
        }else if(printers.count){
            activeIdx=chooseIndex(keys,chosen,known);
            entry=printers[activeIdx];
            ip=entry[@"ip"];
        }
        // Une seule lecture par sens : soit la passerelle du sens A, soit l'imprimante du réseau local.
        for(int attempt=0;attempt<2&&ip;attempt++){
            if(entry){
                ippPort=[entry[@"port"] integerValue] ?: 631;
                ippPath=entry[@"rp"] ?: @"/ipp/print";
                esclPort=[entry[@"scanPort"] integerValue] ?: 80;
                esclPath=entry[@"scanPath"] ?: @"/eSCL";
                adminURL=entry[@"adminurl"] ?: @"";
            }
            full=wantFull||![ip isEqual:fullIP];
            BOOL single=!direct && !manual.length && printers.count==1;
            answer=readDashboard(ip,ippPort,ippPath,esclPort,esclPath,!full,single?expectedModel:nil);
            if(!probe)break;
            probe=NO;
            if([answer hasPrefix:@"ok|"]){fallback=gw;break;}
            // La passerelle ne répond pas comme une imprimante : pas de Wi-Fi Direct. Retour au réseau local.
            fallback=@"";hint=gw;direct=NO;gw=nil;ip=nil;entry=nil;answer=@"offline";
            ippPort=631;ippPath=@"/ipp/print";esclPort=80;esclPath=@"/eSCL";adminURL=@"";
            if(printers.count){activeIdx=chooseIndex(keys,chosen,known);entry=printers[activeIdx];ip=entry[@"ip"];}
        }
#endif
        dispatch_async(dispatch_get_main_queue(),^{
            self.reading=NO;
            if(fallback){if(fallback.length)self.fallbackAccepted=fallback;else self.fallbackRejected=hint;}
            if(self.jobs.active||self.busy){
                [self.view evaluateJavaScript:@"endRefresh()" completionHandler:nil];
                return;
            }
            NSMutableArray *parts=[[[answer stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet] componentsSeparatedByString:@"|"] mutableCopy];
            // L'identifiant ne quitte jamais l'hôte : il est retiré avant la page et le cache.
            NSString *ippUUID=nil;
            if(parts.count==6)parts[1]=stripIdentity(parts[1],&ippUUID);
            if(parts.count==6 && full){
                self.cachedScan=parts[2];
                self.cachedAlign=[[parts[1] componentsSeparatedByString:@","] containsObject:@"align"];
                self.lastFull=[NSDate date];
                self.lastFullIP=ip;
            }else if(parts.count==6){
                // Lecture allégée : capacités du scanner et calibrage repris de la dernière lecture complète.
                parts[2]=self.cachedScan?:@"";
                if(self.cachedAlign)parts[1]=[parts[1] stringByAppendingString:[parts[1] length]?@",align":@"align"];
            }else{
                self.lastFullIP=nil;
            }
            self.jobs.target=parts.count==6?parts.lastObject:nil;
            self.jobs.ippPort=ippPort;
            self.jobs.ippPath=ippPath;
            self.jobs.esclPort=esclPort;
            self.jobs.esclPath=esclPath;
            self.jobs.printCaps=parts.count==6?[parts[1] componentsSeparatedByString:@","]:@[];
            self.jobs.scanCaps=parts.count==6?[parts[2] componentsSeparatedByString:@","]:@[];
            NSString *model=nil;
            if(parts.count==6){
                for(NSString *item in self.jobs.printCaps){
                    if([item hasPrefix:@"model="]){model=[item substringFromIndex:6];break;}
                }
            }
            self.jobs.model=model;
            self.adminURL=adminURL;
            self.wifiTarget=direct?gw:self.jobs.target;
            // Reconnaissance : UUID (IPP, sinon Bonjour), puis nom de service, puis modèle.
            NSString *uuid=ippUUID?:cleanUUID(entry[@"uuid"]);
            NSString *service=localV4(manual)&&!direct?nil:entry[@"name"];
            self.currentKeys=parts.count==6?identityKeys(salt,uuid,service,model?:entry[@"model"]):@[];
            if(parts.count==6&&self.rememberNext){self.rememberNext=NO;[self rememberCurrent];}
#ifdef CHECK_UI
            NSString *stored=nil;
#else
            NSString *stored=knownPrinter();
#endif
            BOOL recognized=stored&&[self.currentKeys containsObject:stored];
#ifndef CHECK_UI
            // Reconnue par un repli et l'UUID est maintenant connu : l'empreinte la plus sûre remplace l'ancienne.
            if(recognized&&uuid&&![stored isEqual:self.currentKeys.firstObject])rememberPrinter(self.currentKeys.firstObject,[self salt]);
#endif
            NSDictionary *info=@{
                @"identity":parts.count!=6?@"":recognized?@"known":@"new",
                @"remembered":@(stored!=nil),
                @"approximate":@(parts.count==6&&!uuid),
                @"hint":hint?:@""
            };
            NSString *safe=parts.count==6?[[parts subarrayWithRange:NSMakeRange(0,5)] componentsJoinedByString:@"|"]:answer;
            NSArray *printerNames=[printers valueForKey:@"name"] ?: @[];
            NSMutableArray *shown=[NSMutableArray array];
            for(NSArray *k in keys)[shown addObject:k.firstObject?:@""];
            self.shownPrinters=shown;
            [self.view callAsyncJavaScript:@"window.receive(answer,direct,printers,selected,paired,hasEws,info)"
                arguments:@{@"answer":safe,@"direct":@(direct),@"printers":printerNames,@"selected":@(activeIdx),@"paired":@(pin.length==32),@"hasEws":@(self.jobs.target.length>0),@"info":info}
                inFrame:nil inContentWorld:WKContentWorld.pageWorld completionHandler:^(id obj, NSError *error){
#ifdef CHECK_UI
                if(error){NSLog(@"JS error %@",error);exit(1);}
                static BOOL started=NO;
                if(started)return;
                started=YES;
                [self.view evaluateJavaScript:@"document.querySelectorAll('nav button')[1].click()" completionHandler:^(id value, NSError *err){
                    if(err || !self.view.acceptsFiles)exit(8);
                    TestDrag *test=[TestDrag new];
                    test.draggingPasteboard=[NSPasteboard pasteboardWithUniqueName];
                    [test.draggingPasteboard writeObjects:@[[NSURL fileURLWithPath:[NSFileManager.defaultManager.currentDirectoryPath stringByAppendingPathComponent:@".lab/synthetic.jpg"]]]];
                    if([self.view draggingEntered:(id)test]!=NSDragOperationCopy || ![self.view performDragOperation:(id)test])exit(9);
                    if(!self.jobs.doc||self.jobs.queue.count)exit(10);
                    if(![self.view performDragOperation:(id)test]||self.jobs.queue.count!=1)exit(11);
                    [test.draggingPasteboard releaseGlobally];
                }];
                [self.view callAsyncJavaScript:@"await Promise.all(document.getAnimations().filter(a=>a.effect.getTiming().iterations!==Infinity).map(a=>a.finished.catch(()=>{})));return true" arguments:@{} inFrame:nil inContentWorld:WKContentWorld.pageWorld completionHandler:^(id value, NSError *animationError){
                if(animationError)exit(1);
                dispatch_after(dispatch_time(DISPATCH_TIME_NOW,NSEC_PER_SEC),dispatch_get_main_queue(),^{
                    [self.view takeSnapshotWithConfiguration:nil completionHandler:^(NSImage *image,NSError *err){
                        NSBitmapImageRep *rep=[NSBitmapImageRep imageRepWithData:image.TIFFRepresentation];
                        [[rep representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:@".lab/view.png" atomically:YES];
                        [self.view evaluateJavaScript:@"(()=>{const t=[Number(getComputedStyle(el('printWork')).opacity),el('status').textContent,el('k').textContent,el('paper').naturalHeight,el('printNow').disabled,el('scanNow').disabled,printing.some(v=>v.includes('uuid')),JSON.stringify(info).includes('0a1b'),el('identity').textContent,supplyColor('#00ffff#ff00ff#ffff00','Tri-color Cartridge').startsWith('linear-gradient'),supplyColor('#000000','Black Cartridge'),supplyColor('#00ffff','Cyan'),supplyLabel('#00ffff#ff00ff#ffff00','Tri-color Cartridge'),supplyLabel('#000000','Black Cartridge'),supplyLabel('','Toner noir'),getComputedStyle(el('status'),'::before').content];if(el('nextFile').hidden)throw Error('queue');for(const b of document.querySelectorAll('nav button')){b.click();if(el('refresh').hidden!==(b.dataset.go!=='0'))throw Error('refresh');t.push(el('heading').textContent)}el('crop').click();if(el('cropKeys').hidden)throw Error('cropKeys');el('cropX').value='10';el('cropX').oninput();if(el('selection').hidden||el('crop').textContent!=='Appliquer')throw Error('cropInput');el('photo').onkeydown({key:'Escape'});if(!el('cropKeys').hidden)throw Error('cropEsc');el('theme').click();t.push(el('theme').getAttribute('aria-pressed'));receive('offline');t.push(el('status').textContent,el('k').textContent,el('printNow').disabled,el('scanNow').disabled);receive('offline');t.push(el('status').textContent,el('k').textContent,el('printNow').disabled,el('scanNow').disabled);document.querySelector('nav button').click();t.push(el('lostHelp').hidden);networkChanged();t.push(failures,el('status').textContent,el('lostHelp').hidden);receive('offline',true);t.push(el('heading').textContent,el('direct').disabled,el('direct').hidden);receive('ok|v=image/jpeg|||',false);t.push(el('heading').textContent,el('status').textContent,el('identity').textContent,[0,300000].includes(nextDelay()));return t})()" completionHandler:^(id result, NSError *e){
                            NSArray *expected=@[@1,@"En ligne",@"60 %",@960,@NO,@NO,@NO,@NO,@"Nouvelle imprimante détectée",@YES,@"#000000",@"#00ffff",@"Couleurs",@"Noir",@"Noir",@"none",@"Vue d’ensemble",@"Impression",@"Numérisation",@"Informations",@"Configuration Wi-Fi",@NO,@"Connexion instable",@"60 %",@YES,@YES,@"Non détectée",@"—",@YES,@YES,@NO,@0,@"Recherche en cours",@YES,@"Configuration Wi-Fi",@NO,@NO,@"Vue d’ensemble",@"En ligne",@"Nouvelle imprimante détectée",@YES];
                            if(e || ![result isKindOfClass:NSArray.class] || [result count]!=expected.count)exit(1);
                            for(int i=0;i<expected.count;i++)if(i!=21 && ![expected[i] isEqual:result[i]]){NSLog(@"Échec du contrôle %d",i);exit(1);}
                            NSLog(@"Dépôt, file, aperçu, actualisation et état hors ligne validés.");
                            [NSApp terminate:nil];
                        }];
                    }];
                });
                }];
#endif
            }];
        });
    });
}
@end
int main(void){
    @autoreleasepool {
        NSApplication *app=NSApplication.sharedApplication;
        [app setActivationPolicy:NSApplicationActivationPolicyRegular];
        Host *host=[Host new];
        app.delegate=host;
        [app run];
    }
    return 0;
}

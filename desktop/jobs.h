#import "media.h"
#import "wifi.h"
#import <arpa/inet.h>
#import <signal.h>
@interface PLJobs : NSObject
@property WKWebView *view;
@property NSWindow *window;
@property NSString *target;
@property NSString *model;
@property NSInteger ippPort;
@property NSString *ippPath;
@property NSInteger esclPort;
@property NSString *esclPath;
@property NSArray<NSString*> *printCaps;
@property NSArray<NSString*> *scanCaps;
@property PLDocument *doc;
@property NSMutableArray<NSURL*> *queue;
@property NSMutableArray<NSData*> *pages;
@property NSInteger selected;
@property int quality;
@property BOOL active;
@property(atomic) BOOL cancelled;
@property(atomic,strong) NSFileHandle *control;
@property NSInteger generation;
// Appelé après une impression ou une numérisation réussie : l'hôte mémorise l'imprimante.
@property (copy) void (^succeeded)(void);
-(void)handle:(NSDictionary*)arg;
@end
@implementation PLJobs
-(void)event:(NSDictionary*)data {
    dispatch_async(dispatch_get_main_queue(),^{
        [self.view callAsyncJavaScript:@"window.jobEvent(eventData)" arguments:@{@"eventData":data}
          inFrame:nil inContentWorld:WKContentWorld.pageWorld completionHandler:nil];
    });
}
-(void)preview:(NSInteger)page gray:(BOOL)gray {
    if(!self.doc)return;
    NSInteger rev=++self.generation;
    PLDocument *doc=self.doc;
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        NSString *photo;
        @synchronized(doc){photo=thumbnail([doc page:page gray:gray]);}
        dispatch_async(dispatch_get_main_queue(),^{
            if(rev==self.generation)[self event:@{@"preview":photo,@"page":@(page),@"total":@(doc.pages)}];
        });
    });
}
-(void)importFiles:(NSArray<NSURL*>*)files gray:(BOOL)gray append:(BOOL)append {
    if(self.active||!files.count)return;
    for(NSURL *url in files){
        NSNumber *size=nil,*regular=nil;
        [url getResourceValue:&size forKey:NSURLFileSizeKey error:nil];
        [url getResourceValue:&regular forKey:NSURLIsRegularFileKey error:nil];
        if(!url.fileURL||!regular.boolValue||!size.longLongValue||size.longLongValue>100*1024*1024||
            ![@[@"pdf",@"jpg",@"jpeg",@"png",@"heic"] containsObject:url.pathExtension.lowercaseString]){
            [self event:@{@"message":@"Choisissez des PDF ou des images JPEG, PNG ou HEIC de 100 Mo maximum."}];
            return;
        }
    }
    if(append&&self.doc){
        [self.queue addObjectsFromArray:files];
        [self event:@{@"waiting":@(self.queue.count),@"message":@"Ajout à la file effectué."}];
        return;
    }
    self.queue=files.mutableCopy;
    [self nextFile:gray];
}
-(void)choose:(BOOL)gray {
    NSOpenPanel *p=[NSOpenPanel openPanel];
    p.allowedContentTypes=@[UTTypePDF,UTTypePNG,UTTypeJPEG,UTTypeHEIC];
    p.allowsMultipleSelection=YES;
    p.canChooseDirectories=NO;
    [p beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse result){
        if(result!=NSModalResponseOK)return;
        [self importFiles:p.URLs gray:gray append:NO];
    }];
}
-(void)nextFile:(BOOL)gray {
    NSURL *file=self.queue.firstObject;
    if(!file)return;
    [self.queue removeObjectAtIndex:0];
    NSNumber *size=nil;
    [file getResourceValue:&size forKey:NSURLFileSizeKey error:nil];
    self.doc=nil;
    self.generation++;
    if(size && size.longLongValue<=100*1024*1024){
        self.doc=[[PLDocument alloc] initWithData:[NSData dataWithContentsOfURL:file] isPDF:[file.pathExtension.lowercaseString isEqual:@"pdf"]];
    }
    if(!self.doc){
        [self.queue removeAllObjects];
        [self event:@{@"reset":@YES,@"message":@"Ouverture impossible. Vérifiez le format et la taille (100 Mo maximum)."}];
        return;
    }
    [self event:@{@"name":file.lastPathComponent,@"total":@(self.doc.pages),@"waiting":@(self.queue.count)}];
    [self preview:1 gray:gray];
}
-(void)showPage{
    self.selected=MAX(0,MIN(self.selected,(NSInteger)self.pages.count-1));
    NSInteger count=self.pages.count;
    NSString *picture=count?thumbnail(self.pages[self.selected]):@"";
    [self event:@{@"scan":picture,@"index":@(self.selected+1),@"pages":@(count)}];
}
-(void)transformScan:(BOOL)rotate rect:(NSArray*)rect{
    if(!self.pages.count)return;
    NSInteger idx=MAX(0,MIN(self.selected,(NSInteger)self.pages.count-1));
    NSData *source=self.pages[idx];
    NSArray *box=[rect isKindOfClass:NSArray.class]?[rect copy]:nil;
    self.active=YES;
    [self event:@{@"message":rotate?@"Rotation…":@"Recadrage…",@"lock":@YES}];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        NSData *bytes=transformPage(source,rotate,box);
        NSString *picture=bytes?thumbnail(bytes):@"";
        dispatch_async(dispatch_get_main_queue(),^{
            if(bytes&&picture.length&&idx<(NSInteger)self.pages.count){
                self.pages[idx]=bytes;
                self.selected=idx;
            }
            NSInteger count=self.pages.count;
            NSString *preview=picture.length?picture:(count?thumbnail(self.pages[self.selected]):@"");
            self.active=NO;
            [self event:@{@"scan":preview,@"index":@(self.selected+1),@"pages":@(count),@"message":bytes?@"":@"Modification impossible.",@"done":@YES,@"lock":@YES}];
        });
    });
}
-(void)save:(NSString*)kind small:(BOOL)small {
    if(!self.pages.count)return;
    BOOL single=[kind isEqual:@"jpg"];
    NSArray *pages=single?@[self.pages[self.selected]]:self.pages.copy;
    NSSavePanel *panel=[NSSavePanel savePanel];
    panel.allowedContentTypes=@[single?UTTypeJPEG:([kind isEqual:@"txt"]?UTTypePlainText:UTTypePDF)];
    panel.nameFieldStringValue=[@"Numérisation." stringByAppendingString:kind];
    [panel beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse r){
        if(r!=NSModalResponseOK)return;
        NSURL *url=panel.URL;
        self.active=YES;
        [self event:@{@"message":@"Export…",@"lock":@YES}];
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
            NSData *bytes=writePages(pages,kind,small);
            BOOL ok=bytes.length&&[bytes writeToURL:url options:NSDataWritingAtomic error:nil];
            dispatch_async(dispatch_get_main_queue(),^{
                self.active=NO;
                [self event:@{@"message":ok?@"Enregistré.":@"Export impossible ou texte absent.",@"done":@YES}];
            });
        });
    }];
}
-(BOOL)turnSheet{
    dispatch_semaphore_t wait=dispatch_semaphore_create(0);
    __block BOOL resume=NO;
    dispatch_async(dispatch_get_main_queue(),^{
        NSAlert *prompt=[NSAlert new];
        prompt.messageText=@"Retournez la feuille";
        prompt.informativeText=@"Remettez-la dans le bac, face vierge vers le haut et haut de page en premier.";
        [prompt addButtonWithTitle:@"Arrêter"];
        [prompt addButtonWithTitle:@"Imprimer le verso"];
        [prompt beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse result){
            resume=result==NSAlertSecondButtonReturn;dispatch_semaphore_signal(wait);
        }];
    });
    dispatch_semaphore_wait(wait,DISPATCH_TIME_FOREVER);
    return resume;
}
-(void)runMaintenance:(BOOL)clean pin:(NSData*)pin{
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        NSString *op=clean?@"POST /DevMgmt/InternalPrintDyn.xml":@"POST /Calibration/Session";
        NSMutableData *body=[NSMutableData data];
        if(clean)ascii(body,@"<InternalPrintDyn xmlns='http://www.hp.com/schemas/imaging/con/ledm/internalprintdyn/2008/03/21'><JobType>cleaningPage</JobType></InternalPrintDyn>");
        PLWifiResult result=transfer(self.target,pin,body,op,NULL);
        dispatch_async(dispatch_get_main_queue(),^{
            self.active=NO;
            NSString *msg=result==PLAcknowledged?(clean?@"Demande acceptée. Attendez la fin du cycle.":@"Demande acceptée. Suivez les indications de l’imprimante."):result==PLUnknown?@"Réponse incertaine. Vérifiez l’imprimante avant de réessayer.":@"Entretien indisponible sur cette imprimante.";
            [self event:@{@"done":@YES,@"message":msg,@"reread":@YES}];
        });
    });
}
-(void)maintenance:(BOOL)clean{
    if(!self.target)return;
    NSAlert *a=[NSAlert new];
    a.messageText=clean?@"Nettoyer les têtes ?":@"Démarrer l’alignement ?";
    a.informativeText=@"Chargez du papier A4 blanc. Cette opération peut consommer de l’encre et du papier.";
    [a addButtonWithTitle:@"Annuler"];[a addButtonWithTitle:@"Démarrer"];
    self.active=YES;
    [a beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse choice){
        if(choice!=NSAlertSecondButtonReturn){self.active=NO;[self event:@{@"done":@YES,@"message":@""}];return;}
        NSData *pin=activePin();
        if(pin.length==32){[self runMaintenance:clean pin:pin];return;}
        confirmPair(self.window,self.target,self.model,^(NSData *paired){
            if(paired.length!=32){
                self.active=NO;
                [self event:@{@"done":@YES,@"message":@"Appairage annulé ou entretien indisponible."}];
                return;
            }
            [self runMaintenance:clean pin:paired];
        });
    }];
}
-(BOOL)supportsPrint:(NSString*)format{
    return [self.printCaps containsObject:[@"v=" stringByAppendingString:format]];
}
// Lance le lecteur Rust. produce, s'il est fourni, livre les parties suivantes du corps une
// par une (pages brutes) : le document entier n'est jamais en mémoire. length est la taille
// totale du corps. wait borne le suivi du travail, en secondes.
-(int)run:(BOOL)printing data:(NSData*)data length:(uint64_t)length parts:(NSInteger)parts produce:(NSData*(^)(NSInteger))produce gray:(BOOL)gray dpi:(int)dpi target:(NSString*)target sides:(NSString*)sides scanSource:(NSString*)scanSource wait:(int)wait {
    struct in_addr address;
    if(!target.length||inet_pton(AF_INET,target.UTF8String,&address)!=1||length>UINT32_MAX)return 10;
    NSTask *task=[NSTask new];
    task.executableURL=[NSBundle.mainBundle.executableURL.URLByDeletingLastPathComponent URLByAppendingPathComponent:@"Reader"];
    task.arguments=@[printing?@"print":@"scan"];
    NSMutableDictionary *env=[NSProcessInfo.processInfo.environment mutableCopy];
    if(self.model.length)env[@"PRINTLOCAL_MODEL"]=self.model;
    if(self.ippPort>0)env[@"PRINTLOCAL_IPP_PORT"]=[NSString stringWithFormat:@"%ld",(long)self.ippPort];
    if(self.ippPath.length)env[@"PRINTLOCAL_IPP_PATH"]=self.ippPath;
    if(self.esclPort>0)env[@"PRINTLOCAL_ESCL_PORT"]=[NSString stringWithFormat:@"%ld",(long)self.esclPort];
    if(self.esclPath.length)env[@"PRINTLOCAL_ESCL_PATH"]=self.esclPath;
    if(sides.length)env[@"PRINTLOCAL_SIDES"]=sides;
    if(scanSource.length)env[@"PRINTLOCAL_SCAN_SOURCE"]=scanSource;
    env[@"PRINTLOCAL_WAIT"]=[NSString stringWithFormat:@"%d",wait];
    task.environment=env;
    NSPipe *input=[NSPipe pipe],*output=[NSPipe pipe];
    task.standardInput=input;task.standardOutput=output;task.standardError=NSFileHandle.fileHandleWithNullDevice;
    if(self.cancelled)return 12;
    if(![task launchAndReturnError:nil])return 10;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW,(int64_t)(wait+60)*NSEC_PER_SEC),dispatch_get_global_queue(QOS_CLASS_UTILITY,0),^{
        if(task.running)[task terminate];
    });
    NSMutableData *frame=[NSMutableData dataWithBytes:&address length:4];
    uint8_t mode=gray | (printing?(((self.doc.media&15)<<1)|(self.quality<<5)):0);
    uint16_t resolution=htons(dpi);
    uint32_t size=htonl((uint32_t)length);
    [frame appendBytes:&mode length:1];
    [frame appendBytes:&resolution length:2];
    [frame appendBytes:&size length:4];
    if(data)[frame appendData:data];
    NSFileHandle *writer=input.fileHandleForWriting;
    BOOL written=[writer writeData:frame error:nil];
    int failure=0;
    for(NSInteger i=0;written&&i<parts;i++)@autoreleasepool{
        if(self.cancelled){failure=12;break;}
        NSData *part=produce(i);
        if(!part.length){failure=14;break;}
        written=[writer writeData:part error:nil];
    }
    if(!written||failure){
        // Le lecteur s'est arrêté avant la fin de l'envoi : rien n'a été transmis à l'imprimante.
        [writer closeFile];[task waitUntilExit];
        if(failure)return failure;
        return task.terminationReason==NSTaskTerminationReasonExit&&task.terminationStatus?task.terminationStatus:11;
    }
    self.control=writer;
    if(self.cancelled)[writer writeData:[NSData dataWithBytes:"x" length:1] error:nil];
    NSData *bytes=[output.fileHandleForReading readDataToEndOfFile];
    [task waitUntilExit];
    self.control=nil;
    [writer closeFile];
    if(task.terminationReason!=NSTaskTerminationReasonExit)return 11;
    int code=task.terminationStatus;
    if(!code&&!printing){
        NSString *picture=thumbnail(bytes);
        if(!picture.length)return 11;
        dispatch_async(dispatch_get_main_queue(),^{
            if(!self.pages)self.pages=[NSMutableArray array];
            [self.pages addObject:bytes];self.selected=self.pages.count-1;
            [self event:@{@"scan":picture,@"index":@(self.selected+1),@"pages":@(self.pages.count)}];
        });
    }
    return code;
}
-(int)run:(BOOL)printing data:(NSData*)data gray:(BOOL)gray dpi:(int)dpi target:(NSString*)target sides:(NSString*)sides scanSource:(NSString*)scanSource wait:(int)wait {
    return [self run:printing data:data length:data.length parts:0 produce:nil gray:gray dpi:dpi target:target sides:sides scanSource:scanSource wait:wait];
}
// Toutes les pages et tous les exemplaires en un seul travail d'images brutes, envoyées page par page.
-(int)rasterJob:(PLDocument*)doc first:(NSInteger)first last:(NSInteger)last copies:(NSInteger)copies pad:(BOOL)pad gray:(BOOL)gray target:(NSString*)target sides:(NSString*)sides wait:(int)wait {
    NSMutableArray<NSNumber*> *order=[NSMutableArray array];
    for(NSInteger c=0;c<copies;c++){
        for(NSInteger pg=first;pg<=last;pg++)[order addObject:@(pg)];
        if(pad && (last-first+1)%2 && c<copies-1)[order addObject:@0];
    }
    int dpi=300;
    NSUInteger page;
    @synchronized(doc){page=[doc rawLengthGray:gray dpi:dpi];}
    uint16_t count=htons((uint16_t)order.count);
    NSMutableData *head=[NSMutableData dataWithBytes:"PLRM" length:4];
    [head appendBytes:&count length:2];
    return [self run:YES data:head length:6+(uint64_t)page*order.count parts:order.count produce:^NSData*(NSInteger i){
        NSInteger pg=order[i].integerValue;
        @synchronized(doc){return pg?[doc rawPage:pg gray:gray dpi:dpi]:[doc rawBlankGray:gray dpi:dpi];}
    } gray:gray dpi:dpi target:target sides:sides scanSource:nil wait:wait];
}
-(void)start:(BOOL)printing parameters:(NSDictionary*)arg {
    NSString *target=self.target;
    PLDocument *doc=self.doc;
    int dpi=[arg[@"dpi"] intValue],copies=[arg[@"copies"] intValue];
    BOOL gray=[arg[@"gray"] boolValue];
    NSInteger first=[arg[@"first"] integerValue],last=[arg[@"last"] integerValue];
    NSString *scanSource=[arg[@"source"] isKindOfClass:NSString.class]?arg[@"source"]:@"platen";
    if(!target.length || (printing && (!doc||copies<1||copies>10||first<1||last>doc.pages||last<first||last-first>=100)) ||
       (!printing&&![@[@75,@100,@150,@200,@300,@600] containsObject:@(dpi)])){
        [self event:@{@"message":@"Vérifiez la connexion et les options sélectionnées.",@"done":@YES}];return;
    }
    self.quality=[arg[@"quality"] intValue];
    if(self.quality<3||self.quality>5)self.quality=0;
    BOOL raster=[self supportsPrint:@"image/pwg-raster"]||[self supportsPrint:@"image/urf"];
    BOOL usePDF=printing && doc.isPDF && [self supportsPrint:@"application/pdf"];
    BOOL useJPEG=printing && !usePDF && [self supportsPrint:@"image/jpeg"];
    BOOL useRaster=printing && !usePDF && !useJPEG && raster;
    if(printing && !usePDF && !useJPEG && !useRaster)useJPEG=YES;
    // Paysage : retournement sur le petit côté, sinon les versos sortent à l'envers.
    NSString *duplexSides=doc.landscape?@"two-sided-short-edge":@"two-sided-long-edge";
    BOOL wantsDuplex=printing && [arg[@"duplex"] boolValue] && first!=last;
    // Le recto verso automatique exige un seul travail : PDF ou images brutes. Un JPEG ne porte qu'une page.
    BOOL autoDuplex=wantsDuplex && [self supportsPrint:duplexSides] && (usePDF||raster);
    BOOL manualDuplex=wantsDuplex && !autoDuplex;
    // Un seul travail par impression dès que le format le permet.
    BOOL batch=printing && !manualDuplex && (autoDuplex||usePDF||useRaster);
    BOOL pad=autoDuplex && copies>1 && (last-first+1)%2;

    NSInteger count=printing?(last-first+1)*copies:1;
    int wait=printing?(int)MIN(3600,MAX(120,60+15*count)):180;
    NSAlert *prompt=[NSAlert new];
    prompt.messageText=printing?[NSString stringWithFormat:@"Imprimer %ld page%@ ?",(long)count,count>1?@"s":@""]:@"Numériser le document ?";
    NSString *srcLabel=[scanSource isEqual:@"adf-duplex"]?@"Chargeur recto-verso":[scanSource isEqual:@"adf"]?@"Chargeur (ADF)":@"Vitre";
    NSString *mode=gray?@"Niveaux de gris":@"Couleur";
    NSString *detail=[NSString stringWithFormat:@"%@ · %d ppp · %@",srcLabel,dpi,mode];
    if(printing){
        NSString *size=@[@"A4",@"A5",@"Lettre US",@"A6",@"A3",@"Légal US",@"Executive",@"B5 JIS",@"Photo 10×15 cm",@"Photo 13×18 cm",@"Photo 20×25 cm",@"Hagaki",@"Enveloppe DL",@"Enveloppe C6",@"Enveloppe N°10"][doc.media];
        NSString *duplexText=autoDuplex?@"Recto verso automatique":manualDuplex?@"Recto verso manuel":@"Recto";
        detail=[NSString stringWithFormat:@"Pages %ld à %ld · %d ex. · %@ · %@ · %@ · %@",(long)first,(long)last,copies,size,mode,doc.landscape?@"Paysage":@"Portrait",duplexText];
    }
    NSString *name=self.model.length?self.model:@"Imprimante locale";
    prompt.informativeText=[NSString stringWithFormat:@"%@\n%@ · Transfert non chiffré.",detail,name];
    [prompt addButtonWithTitle:@"Annuler"];
    [prompt addButtonWithTitle:printing?@"Imprimer":@"Numériser"];
    self.active=YES;self.cancelled=NO;
    [prompt beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse choice){
        if(choice!=NSAlertSecondButtonReturn){
            self.active=NO;[self event:@{@"message":@"Aucune commande envoyée.",@"done":@YES}];return;
        }
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
            NSInteger completed=0;
            int code=-1;
            if(batch){
                [self event:@{@"message":autoDuplex?@"Impression recto verso en cours…":@"Impression en cours…",@"running":@YES,@"current":@0,@"count":@1}];
                NSString *sides=autoDuplex?duplexSides:@"one-sided";
                if(usePDF){
                    NSData *payload;
                    @synchronized(doc){payload=[doc pdfPagesFrom:first to:last copies:copies pad:pad];}
                    if(payload.length && payload.length<=44*1024*1024)code=[self run:YES data:payload gray:gray dpi:dpi target:target sides:sides scanSource:nil wait:wait];
                    else if(autoDuplex)code=14;
                }else{
                    code=[self rasterJob:doc first:first last:last copies:copies pad:pad gray:gray target:target sides:sides wait:wait];
                    // 14 : document trop lourd, refusé avant tout envoi. Le simple face repasse page par page.
                    if(code==14 && !autoDuplex)code=-1;
                }
                if(!code)completed=count;
            }
            if(code==-1){
                code=0;
                for(NSInteger n=0;n<count;n++)@autoreleasepool{
                    if(self.cancelled){code=12;break;}
                    NSInteger page=printing?first+n%(last-first+1):0;
                    if(manualDuplex && (page-first)%2 && ![self turnSheet]){code=12;break;}
                    NSString *msg=printing?[NSString stringWithFormat:@"Impression · Page %ld sur %ld",(long)n+1,(long)count]:@"Numérisation en cours…";
                    [self event:@{@"message":msg,@"running":@YES,@"current":@(completed),@"count":@(count)}];
                    NSData *payload=nil;
                    if(printing){
                        @synchronized(doc){
                            if(usePDF)payload=[doc pdfPagesFrom:page to:page copies:1 pad:NO];
                            else if(useRaster)payload=[doc rawPage:page gray:gray dpi:300];
                            else payload=[doc page:page gray:gray];
                        }
                        if(!payload.length||payload.length>44*1024*1024){code=14;break;}
                    }
                    code=[self run:printing data:payload gray:gray dpi:dpi target:target sides:@"one-sided" scanSource:scanSource wait:180];
                    if(code)break;
                    completed++;
                }
            }
            NSString *msg;
            switch(code){
                case 0: msg=printing?@"Impression terminée.":@"";break;
                case 10: msg=@"Envoi bloqué. Actualisez la connexion et vérifiez les capacités.";break;
                case 12: msg=@"Tâche arrêtée.";break;
                case 13: msg=@"Travail refusé ou interrompu par l’imprimante. Vérifiez l’appareil.";break;
                case 14: msg=@"Document trop lourd ou page impossible à convertir pour l’imprimante.";break;
                default: msg=@"État incertain. Vérifiez l’imprimante avant toute nouvelle tentative.";
            }
            if(printing&&code)msg=[msg stringByAppendingFormat:@" %ld/%ld page(s).",(long)completed,(long)count];
            dispatch_async(dispatch_get_main_queue(),^{
                self.active=NO;
                if(code==0&&self.succeeded)self.succeeded();
                [self event:@{@"message":msg,@"done":@YES,@"reread":@(printing)}];
            });
        });
    }];
}
-(void)handle:(NSDictionary*)arg {
    NSString *action=arg[@"action"];
    if([action isEqual:@"cancel"]&&self.active){
        self.cancelled=YES;
        [self.control writeData:[NSData dataWithBytes:"x" length:1] error:nil];
        return;
    }
    if(self.active)return;
    if([action isEqual:@"choose"])[self choose:[arg[@"gray"] boolValue]];
    if([action isEqual:@"clean"]||[action isEqual:@"align"]){[self maintenance:[action isEqual:@"clean"]];return;}
    if([action isEqual:@"preview"]){
        NSInteger paper=[arg[@"paper"] integerValue];
        if(paper<0||paper>14)return;
        self.doc.media=paper;self.doc.landscape=[arg[@"landscape"] boolValue];
    }
    if([action isEqual:@"preview"])[self preview:[arg[@"page"] integerValue] gray:[arg[@"gray"] boolValue]];
    if([action isEqual:@"nextFile"])[self nextFile:[arg[@"gray"] boolValue]];
    if([action isEqual:@"clear"]){self.queue=nil;self.doc=nil;self.generation++;}
    if([action isEqual:@"discard"]&&self.pages.count){[self.pages removeObjectAtIndex:self.selected];[self showPage];}
    if([action isEqual:@"select"]){self.selected=[arg[@"index"] integerValue]-1;[self showPage];}
    if(([action isEqual:@"rotate"]||[action isEqual:@"crop"])&&self.pages.count){
        [self transformScan:[action isEqual:@"rotate"] rect:arg[@"rect"]];
        return;
    }
    if([action isEqual:@"save"] && [@[@"pdf",@"jpg",@"txt"] containsObject:arg[@"kind"]])[self save:arg[@"kind"] small:[arg[@"small"] boolValue]];
    if([action isEqual:@"print"]||[action isEqual:@"scan"])[self start:[action isEqual:@"print"] parameters:arg];
}
@end

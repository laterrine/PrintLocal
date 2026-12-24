#import "wifi.h"
@interface PLWifi : NSObject
@property NSWindow *window;
@property NSData *pin;
@property (copy) void (^finish)(NSString *,BOOL);
@property NSString *host;
@property NSString *model;
@property NSComboBox *ssid;
@property NSArray *networks;
@property NSSecureTextField *key;
@property NSTextField *error;
@property NSAlert *form;
// Réseau choisi dans la liste de la page : prérempli dans le formulaire natif, la clé n'entre jamais dans la page.
@property NSString *prefill;
// Appelé quand un appairage vient d'être enregistré.
@property (copy) void (^paired)(void);
-(void)begin:(NSString*)target;
-(void)list:(NSString*)target pair:(BOOL)pair done:(void (^)(NSArray<NSDictionary*> *networks,NSString *error))done;
@end

// Lecture seule, par la connexion HTTPS appairée. Uniquement à la demande de l'utilisateur.
static NSArray<NSDictionary*> *visibleNetworks(NSString *host,NSData *pin) {
    NSArray *entries=nil;
    if(transfer(host,pin,nil,@"GET /IoMgmt/Adapters/Wifi0/WifiNetworks",&entries)!=PLVerified)return nil;
    return entries;
}

@implementation PLWifi
-(void)withPin:(NSString*)target pair:(BOOL)pair then:(void (^)(NSString *error))next {
    self.host=target;
    if(!localV4(target)){next(@"Connectez le Mac au Wi-Fi de l’imprimante.");return;}
    self.pin=activePin();
    if(self.pin.length==32){next(nil);return;}
    if(!pair){next(@"Appairez l’imprimante pour voir les réseaux qu’elle détecte.");return;}
    confirmPair(self.window,target,self.model,^(NSData *pin){
        if(pin.length!=32){next(@"Appairage annulé ou service HTTPS indisponible.");return;}
        self.pin=pin;
        if(self.paired)self.paired();
        next(nil);
    });
}
-(void)begin:(NSString*)target {
    [self withPin:target pair:YES then:^(NSString *error){
        if(error)self.finish(error,NO);
        else [self probeAndPresent];
    }];
}
-(void)list:(NSString*)target pair:(BOOL)pair done:(void (^)(NSArray<NSDictionary*> *,NSString *))done {
    [self withPin:target pair:pair then:^(NSString *error){
        if(error){done(nil,error);return;}
        NSString *host=self.host;NSData *pin=self.pin;
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
            NSArray *entries=visibleNetworks(host,pin);
            dispatch_async(dispatch_get_main_queue(),^{
                done(entries,entries?nil:@"Liste indisponible. Imprimante ou certificat non reconnu.");
            });
        });
    }];
}
-(void)probeAndPresent {
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
        PLWifiResult state=exchange(self.host,self.pin,nil);
        if(state==PLVerified){
            if(!self.networks.count&&!self.prefill.length)self.networks=[visibleNetworks(self.host,self.pin) valueForKey:@"ssid"];
        }
        dispatch_async(dispatch_get_main_queue(),^{
            if(state!=PLVerified){
                self.finish(@"Imprimante ou certificat non reconnu. Aucune clé envoyée.",NO);
            }else [self present];
        });
    });
}
-(void)present {
    NSAlert *a=[NSAlert new];
    self.form=a;
    a.messageText=self.model.length?[NSString stringWithFormat:@"Connecter %@",self.model]:@"Connecter l’imprimante";
    a.informativeText=@"WPA2 personnel · 2,4 GHz";
    NSView *box=[[NSView alloc] initWithFrame:NSMakeRect(0,0,350,170)];
    NSTextField *s=[NSTextField labelWithString:@"Réseau Wi-Fi"];
    s.frame=NSMakeRect(0,145,345,20);
    self.ssid=[[NSComboBox alloc] initWithFrame:NSMakeRect(0,111,346,28)];
    [self.ssid addItemsWithObjectValues:self.networks?:@[]];
    self.networks=nil;
    if(self.prefill.length)self.ssid.stringValue=self.prefill;
    self.prefill=nil;
    self.ssid.placeholderString=self.ssid.numberOfItems?@"Choisir un réseau":@"Saisir le nom du Wi-Fi";
    self.ssid.numberOfVisibleItems=6;
    self.ssid.completes=YES;
    self.ssid.accessibilityLabel=s.stringValue;
    NSTextField *p=[NSTextField labelWithString:@"Mot de passe Wi-Fi"];
    p.frame=NSMakeRect(0,82,345,20);
    self.key=[[NSSecureTextField alloc] initWithFrame:NSMakeRect(0,49,346,28)];
    self.key.placeholderString=@"8 à 63 caractères ASCII";
    self.key.accessibilityLabel=p.stringValue;
    self.error=[NSTextField wrappingLabelWithString:@""];
    self.error.frame=NSMakeRect(0,0,346,42);
    self.error.textColor=NSColor.systemRedColor;
    for(NSView *v in @[s,self.ssid,p,self.key,self.error])[box addSubview:v];
    self.ssid.nextKeyView=self.key;
    a.accessoryView=box;
    NSButton *next=[a addButtonWithTitle:@"Continuer"];
    [a addButtonWithTitle:@"Annuler"];
    next.target=self;next.action=@selector(validate:);
    a.window.initialFirstResponder=self.ssid.stringValue.length?self.key:self.ssid;
    [a beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse result){
        self.form=nil;
        if(result!=NSModalResponseOK){
            [self clear];self.finish(@"Configuration annulée. Aucune clé envoyée.",NO);return;
        }
        [self confirm];
    }];
}
-(void)validate:(id)sender {
    if(!validNetwork(self.ssid.stringValue,self.key.stringValue)){
        self.error.stringValue=@"Vérifiez le nom (1 à 32 octets UTF-8) et la clé (8 à 63 caractères ASCII imprimables).";
        NSBeep();return;
    }
    [self.window endSheet:self.form.window returnCode:NSModalResponseOK];
}
-(void)clear {
    self.key.stringValue=@"";self.ssid.stringValue=@"";
    self.ssid=nil;self.key=nil;self.error=nil;
}
-(PLWifiResult)submit:(NSMutableData *)xml {
    return exchange(self.host,self.pin,xml);
}
-(void)confirm {
    NSAlert *confirm=[NSAlert new];
    confirm.messageText=@"Remplacer le profil Wi-Fi de l’imprimante ?";
    confirm.informativeText=[NSString stringWithFormat:@"« %@ »\nL’imprimante peut se déconnecter. En cas d’erreur, utilisez Wi-Fi Direct.",self.ssid.stringValue];
    [confirm addButtonWithTitle:@"Annuler"];
    [confirm addButtonWithTitle:@"Connecter l’imprimante"];
    [confirm beginSheetModalForWindow:self.window completionHandler:^(NSModalResponse choice){
        if(choice!=NSAlertSecondButtonReturn){
            [self clear];self.finish(@"Configuration annulée. Aucune clé envoyée.",NO);return;
        }
        NSMutableData *xml=profile(self.ssid.stringValue,self.key.stringValue);
        [self clear];
        if(!xml){self.finish(@"Paramètres invalides. Rien n’a été envoyé.",NO);return;}
        dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
            PLWifiResult r=[self submit:xml];
            wipe(xml);
            dispatch_async(dispatch_get_main_queue(),^{
                NSString *message;
                switch(r){
                    case PLAcknowledged:message=@"Demande acceptée. Recherche de l’imprimante sur votre réseau…";break;
                    case PLRejected:message=@"Accès refusé par l’imprimante. Vérifiez le mode de configuration.";break;
                    case PLUnavailable:message=@"Connexion sécurisée impossible. La clé n’a pas été transmise.";break;
                    default:message=@"Connexion interrompue. Recherche de l’imprimante sur votre réseau…";
                }
                self.finish(message,r==PLAcknowledged||r==PLUnknown);
            });
        });
    }];
}
@end

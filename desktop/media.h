#import <Cocoa/Cocoa.h>
#import <ImageIO/ImageIO.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

static CGImageRef decodeImage(NSData *data, int edge) CF_RETURNS_RETAINED {
    if(!data.length)return NULL;
    CGImageSourceRef src=CGImageSourceCreateWithData((__bridge CFDataRef)data,NULL);
    if(!src)return NULL;
    NSDictionary *options=@{(__bridge NSString*)kCGImageSourceCreateThumbnailFromImageAlways:@YES,
                            (__bridge NSString*)kCGImageSourceCreateThumbnailWithTransform:@YES,
                            (__bridge NSString*)kCGImageSourceThumbnailMaxPixelSize:@(edge)};
    CGImageRef img=CGImageSourceCreateThumbnailAtIndex(src,0,(__bridge CFDictionaryRef)options);
    CFRelease(src);
    return img;
}
static NSData *encodeJPEG(CGImageRef img){
    if(!img)return nil;
    NSMutableData *out=[NSMutableData data];
    CGImageDestinationRef dest=CGImageDestinationCreateWithData((__bridge CFMutableDataRef)out,CFSTR("public.jpeg"),1,NULL);
    if(!dest)return nil;
    NSDictionary *params=@{(__bridge NSString*)kCGImageDestinationLossyCompressionQuality:@0.94};
    CGImageDestinationAddImage(dest,img,(__bridge CFDictionaryRef)params);
    BOOL ok=CGImageDestinationFinalize(dest);
    CFRelease(dest);
    return ok?out:nil;
}
static NSString *thumbnail(NSData *data) {
    CGImageRef img=decodeImage(data,960);
    if(!img)return @"";
    NSData *jpg=encodeJPEG(img);
    CGImageRelease(img);
    return [jpg base64EncodedStringWithOptions:0] ?: @"";
}
static CGRect fit(CGSize s,CGRect box){
    CGFloat scale=MIN(box.size.width/s.width,box.size.height/s.height);
    return CGRectMake(CGRectGetMidX(box)-s.width*scale/2,CGRectGetMidY(box)-s.height*scale/2,s.width*scale,s.height*scale);
}
#import "pages.h"

static const CGSize PLMediaPx[]={
    {2480,3508},{1748,2480},{2550,3300},{1240,1748},
    {3508,4961},{2550,4200},{2175,3150},{2150,3035},
    {1200,1800},{1500,2100},{2400,3000},{1181,1748},
    {1299,2598},{1346,1913},{1238,2850}
};

@interface PLDocument : NSObject {
    CGPDFDocumentRef pdf;
    CGImageRef image;
}
@property(readonly) NSInteger pages;
@property(readonly) BOOL isPDF;
@property NSInteger media;
@property BOOL landscape;
-(instancetype)initWithData:(NSData*)data isPDF:(BOOL)isPDF;
-(NSData*)page:(NSInteger)index gray:(BOOL)gray;
-(NSData*)pdfPagesFrom:(NSInteger)first to:(NSInteger)last copies:(NSInteger)copies pad:(BOOL)pad;
-(NSData*)rawPage:(NSInteger)index gray:(BOOL)gray dpi:(int)dpi;
-(NSData*)rawBlankGray:(BOOL)gray dpi:(int)dpi;
-(NSUInteger)rawLengthGray:(BOOL)gray dpi:(int)dpi;
@end
@implementation PLDocument
-(instancetype)initWithData:(NSData*)data isPDF:(BOOL)isPDF {
    self=[super init];
    if(!self||!data.length||data.length>100*1024*1024)return nil;
    _isPDF=isPDF;
    if(isPDF){
        CGDataProviderRef source=CGDataProviderCreateWithCFData((__bridge CFDataRef)data);
        pdf=CGPDFDocumentCreateWithProvider(source);
        CGDataProviderRelease(source);
        if(!pdf||!CGPDFDocumentIsUnlocked(pdf)||!CGPDFDocumentAllowsPrinting(pdf))return nil;
        _pages=CGPDFDocumentGetNumberOfPages(pdf);
    }else{
        image=decodeImage(data,3508);
        if(!image)return nil;
        _pages=1;
    }
    return _pages>0?self:nil;
}
-(void)dealloc{if(pdf)CGPDFDocumentRelease(pdf);if(image)CGImageRelease(image);}
-(BOOL)drawPage:(NSInteger)index into:(CGContextRef)ctx width:(CGFloat)w height:(CGFloat)h margin:(CGFloat)margin{
    if(index<1||index>self.pages||!ctx)return NO;
    CGContextSaveGState(ctx);
    if(self.landscape){
        CGContextTranslateCTM(ctx,w,0);
        CGContextRotateCTM(ctx,M_PI_2);
        CGFloat temp=w; w=h; h=temp;
    }
    CGRect sheet=CGRectMake(0,0,w,h), box=CGRectInset(sheet,margin,margin);
    CGContextSetGrayFillColor(ctx,1,1);
    CGContextFillRect(ctx,sheet);
    CGContextSetInterpolationQuality(ctx,kCGInterpolationHigh);
    if(pdf){
        CGPDFPageRef pg=CGPDFDocumentGetPage(pdf,index);
        if(!pg){CGContextRestoreGState(ctx);return NO;}
        CGContextClipToRect(ctx,box);
        CGRect crop=CGPDFPageGetBoxRect(pg,kCGPDFCropBox);
        int angle=CGPDFPageGetRotationAngle(pg);
        CGSize size=angle%180?CGSizeMake(crop.size.height,crop.size.width):crop.size;
        if(size.width<=0||size.height<=0){CGContextRestoreGState(ctx);return NO;}
        CGRect target=fit(size,box);
        CGContextTranslateCTM(ctx,target.origin.x,target.origin.y);
        CGContextScaleCTM(ctx,target.size.width/size.width,target.size.height/size.height);
        CGContextConcatCTM(ctx,CGPDFPageGetDrawingTransform(pg,kCGPDFCropBox,(CGRect){CGPointZero,size},0,true));
        CGContextDrawPDFPage(ctx,pg);
    }else{
        CGContextDrawImage(ctx,fit(CGSizeMake(CGImageGetWidth(image),CGImageGetHeight(image)),box),image);
    }
    CGContextRestoreGState(ctx);
    return YES;
}
-(NSData*)page:(NSInteger)index gray:(BOOL)gray{
    if(index<1||index>self.pages)return nil;
    CGColorSpaceRef space=gray?CGColorSpaceCreateDeviceGray():CGColorSpaceCreateDeviceRGB();
    NSInteger mediaIndex=MAX(0,MIN(self.media,(NSInteger)(sizeof(PLMediaPx)/sizeof(PLMediaPx[0]))-1));
    CGSize paper=PLMediaPx[mediaIndex];
    int w=paper.width,h=paper.height;
    CGContextRef ctx=CGBitmapContextCreate(NULL,w,h,8,0,space,(CGBitmapInfo)(gray?kCGImageAlphaNone:kCGImageAlphaNoneSkipLast));
    CGColorSpaceRelease(space);
    if(!ctx)return nil;
    BOOL ok=[self drawPage:index into:ctx width:w height:h margin:100];
    CGImageRef frame=ok?CGBitmapContextCreateImage(ctx):NULL;
    CGContextRelease(ctx);
    NSData *bytes=encodeJPEG(frame);
    if(frame)CGImageRelease(frame);
    return bytes;
}
// pad : page blanche entre deux exemplaires d'un nombre impair de pages, pour que chaque
// exemplaire recto verso commence sur une nouvelle feuille.
-(NSData*)pdfPagesFrom:(NSInteger)first to:(NSInteger)last copies:(NSInteger)copies pad:(BOOL)pad{
    if(first<1||last>self.pages||last<first||copies<1)return nil;
    NSInteger mediaIndex=MAX(0,MIN(self.media,(NSInteger)(sizeof(PLMediaPx)/sizeof(PLMediaPx[0]))-1));
    CGSize px=PLMediaPx[mediaIndex];
    CGFloat w=px.width*72.0/300.0, h=px.height*72.0/300.0;
    CGRect box=CGRectMake(0,0,w,h);
    NSMutableData *out=[NSMutableData data];
    CGDataConsumerRef sink=CGDataConsumerCreateWithCFData((__bridge CFMutableDataRef)out);
    CGContextRef ctx=CGPDFContextCreate(sink,&box,NULL);
    CGDataConsumerRelease(sink);
    if(!ctx)return nil;
    NSData *bounds=[NSData dataWithBytes:&box length:sizeof box];
    BOOL ok=YES;
    for(NSInteger c=0;c<copies&&ok;c++){
        for(NSInteger pg=first;pg<=last&&ok;pg++){
            CGPDFContextBeginPage(ctx,(__bridge CFDictionaryRef)@{(__bridge NSString*)kCGPDFContextMediaBox:bounds});
            ok=[self drawPage:pg into:ctx width:w height:h margin:24.0];
            CGPDFContextEndPage(ctx);
        }
        if(ok && pad && (last-first+1)%2 && c<copies-1){
            CGPDFContextBeginPage(ctx,(__bridge CFDictionaryRef)@{(__bridge NSString*)kCGPDFContextMediaBox:bounds});
            CGContextSetGrayFillColor(ctx,1,1);
            CGContextFillRect(ctx,box);
            CGPDFContextEndPage(ctx);
        }
    }
    CGPDFContextClose(ctx);
    CGContextRelease(ctx);
    return ok&&out.length?out:nil;
}
// Dimensions d'une page brute. L'A3 est limité à 200 ppp.
-(void)rawWidth:(int*)w height:(int*)h dpi:(int*)useDpi from:(int)dpi{
    NSInteger mediaIndex=MAX(0,MIN(self.media,(NSInteger)(sizeof(PLMediaPx)/sizeof(PLMediaPx[0]))-1));
    CGSize base=PLMediaPx[mediaIndex];
    *useDpi=(mediaIndex==4 && dpi>200)?200:dpi;
    *w=MAX(1,(int)llround(base.width**useDpi/300.0));
    *h=MAX(1,(int)llround(base.height**useDpi/300.0));
}
static NSMutableData *rawHeader(int w,int h,int dpi,BOOL gray){
    uint8_t hdr[15]={
        'P','L','R','0',
        (uint8_t)(w>>24),(uint8_t)(w>>16),(uint8_t)(w>>8),(uint8_t)w,
        (uint8_t)(h>>24),(uint8_t)(h>>16),(uint8_t)(h>>8),(uint8_t)h,
        (uint8_t)(dpi>>8),(uint8_t)dpi,(uint8_t)(gray?1:0)
    };
    NSMutableData *out=[NSMutableData dataWithCapacity:15+(size_t)w*h*(gray?1:3)];
    [out appendBytes:hdr length:15];
    return out;
}
-(NSUInteger)rawLengthGray:(BOOL)gray dpi:(int)dpi{
    int w,h,useDpi;
    [self rawWidth:&w height:&h dpi:&useDpi from:dpi];
    return 15+(NSUInteger)w*h*(gray?1:3);
}
-(NSData*)rawBlankGray:(BOOL)gray dpi:(int)dpi{
    int w,h,useDpi;
    [self rawWidth:&w height:&h dpi:&useDpi from:dpi];
    NSMutableData *out=rawHeader(w,h,useDpi,gray);
    size_t n=(size_t)w*h*(gray?1:3);
    [out increaseLengthBy:n];
    memset((uint8_t*)out.mutableBytes+15,255,n);
    return out;
}
-(NSData*)rawPage:(NSInteger)index gray:(BOOL)gray dpi:(int)dpi{
    if(index<1||index>self.pages||dpi<75)return nil;
    int w,h,useDpi;
    [self rawWidth:&w height:&h dpi:&useDpi from:dpi];
    CGColorSpaceRef space=gray?CGColorSpaceCreateDeviceGray():CGColorSpaceCreateDeviceRGB();
    CGContextRef ctx=CGBitmapContextCreate(NULL,w,h,8,gray?w:w*4,space,(CGBitmapInfo)(gray?kCGImageAlphaNone:kCGImageAlphaNoneSkipLast));
    CGColorSpaceRelease(space);
    if(!ctx)return nil;
    BOOL ok=[self drawPage:index into:ctx width:w height:h margin:(CGFloat)useDpi/3.0];
    if(!ok){CGContextRelease(ctx);return nil;}
    const uint8_t *buf=CGBitmapContextGetData(ctx);
    size_t bpr=CGBitmapContextGetBytesPerRow(ctx);
    NSMutableData *out=rawHeader(w,h,useDpi,gray);
    if(gray){
        for(int y=0;y<h;y++)[out appendBytes:buf+y*bpr length:w];
    }else{
        NSMutableData *row=[NSMutableData dataWithLength:(size_t)w*3];
        uint8_t *dst=row.mutableBytes;
        for(int y=0;y<h;y++){
            const uint8_t *src=buf+y*bpr;
            for(int x=0;x<w;x++){
                dst[x*3]=src[x*4];
                dst[x*3+1]=src[x*4+1];
                dst[x*3+2]=src[x*4+2];
            }
            [out appendData:row];
        }
    }
    CGContextRelease(ctx);
    return out;
}
@end

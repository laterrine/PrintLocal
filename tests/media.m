#import "../desktop/media.h"
#include <assert.h>
int main(void){
 @autoreleasepool {
    NSMutableData *source=[NSMutableData data];
    CGRect box=CGRectMake(0,0,500,700);
    CGDataConsumerRef out=CGDataConsumerCreateWithCFData((__bridge CFMutableDataRef)source);
    CGContextRef ctx=CGPDFContextCreate(out,&box,NULL);
    CGDataConsumerRelease(out);
    for(int i=0;i<2;i++){
        CGPDFContextBeginPage(ctx,NULL);
        CGContextSetRGBFillColor(ctx,0.12,0.48,0.82,1);
        CGContextFillRect(ctx,CGRectMake(40,560,420,100));
        CGContextSetRGBFillColor(ctx,0.12,0.14,0.17,1);
        for(int j=0;j<8+i;j++)CGContextFillRect(ctx,CGRectMake(40,500-j*25,400-j*18,6));
        CGPDFContextEndPage(ctx);
    }
    CGPDFContextClose(ctx);CGContextRelease(ctx);
    PLDocument *doc=[[PLDocument alloc] initWithData:source isPDF:YES];
    assert(doc.pages==2 && ![doc page:3 gray:NO]);
    for(int i=0;i<2;i++){
        NSData *bytes=[doc page:i+1 gray:i];
        assert(bytes.length>1000&&thumbnail(bytes).length>0);
        CGImageRef img=decodeImage(bytes,4096);
        assert(CGImageGetWidth(img)==2480 && CGImageGetHeight(img)==3508);
        CGImageRelease(img);
        PLDocument *photo=[[PLDocument alloc] initWithData:bytes isPDF:NO];
        assert(photo.pages==1 && [photo page:1 gray:YES].length>1000);
        NSData *pdf=writePages(@[bytes],@"pdf",NO);
        assert([[[PLDocument alloc] initWithData:pdf isPDF:YES] pages]==1);
        assert([[[PLDocument alloc] initWithData:writePages(@[bytes,bytes],@"pdf",YES) isPDF:YES] pages]==2);
        assert(transformPage(bytes,YES,nil).length>0);
        assert(transformPage(bytes,NO,@[@0,@0,@0.5,@0.5]).length>0);
        assert(writePages(@[bytes],@"jpg",YES).length<bytes.length);
        if(!i)[bytes writeToFile:@".lab/synthetic.jpg" atomically:YES];
    }
    doc.media=1; doc.landscape=YES;
    CGImageRef a5=decodeImage([doc page:1 gray:NO],4096);
    assert(CGImageGetWidth(a5)==1748 && CGImageGetHeight(a5)==2480);
    CGImageRelease(a5);
    // Recto verso : page blanche entre exemplaires d'un nombre impair de pages.
    PLDocument *(^reopen)(NSData*)=^(NSData *d){return [[PLDocument alloc] initWithData:d isPDF:YES];};
    assert(reopen([doc pdfPagesFrom:1 to:1 copies:3 pad:YES]).pages==5);
    assert(reopen([doc pdfPagesFrom:1 to:2 copies:2 pad:YES]).pages==4);
    assert(reopen([doc pdfPagesFrom:1 to:1 copies:2 pad:NO]).pages==2);
    // La taille annoncée au lecteur correspond exactement aux pages brutes envoyées.
    for(int g=0;g<2;g++){
        NSUInteger n=[doc rawLengthGray:g dpi:300];
        assert([doc rawPage:1 gray:g dpi:300].length==n && [doc rawBlankGray:g dpi:300].length==n);
    }
    doc.media=4;
    assert([doc rawPage:1 gray:NO dpi:300].length==[doc rawLengthGray:NO dpi:300]);
    assert(!thumbnail([NSData data]).length);
    puts("PDF 2 pages, JPEG couleur/gris, aperçu, export PDF, recto verso et limites validés.");
 }
}

#import <Vision/Vision.h>

static NSData *transformPage(NSData *data, BOOL rotate, NSArray *crop){
    CGImageRef source=decodeImage(data,7200);
    if(!source)return nil;
    size_t w=CGImageGetWidth(source),h=CGImageGetHeight(source);
    CGImageRef output=NULL;
    if(rotate){
        CGColorSpaceRef space=CGColorSpaceCreateDeviceRGB();
        CGContextRef ctx=CGBitmapContextCreate(NULL,h,w,8,0,space,(CGBitmapInfo)kCGImageAlphaNoneSkipLast);
        CGColorSpaceRelease(space);
        if(ctx){
            CGContextTranslateCTM(ctx,0,w);
            CGContextRotateCTM(ctx,-M_PI_2);
            CGContextDrawImage(ctx,CGRectMake(0,0,w,h),source);
            output=CGBitmapContextCreateImage(ctx);
            CGContextRelease(ctx);
        }
    }else if(crop.count==4){
        CGRect r=CGRectMake([crop[0] doubleValue]*w,[crop[1] doubleValue]*h,[crop[2] doubleValue]*w,[crop[3] doubleValue]*h);
        r=CGRectIntersection(r,CGRectMake(0,0,w,h));
        if(r.size.width>=16&&r.size.height>=16)output=CGImageCreateWithImageInRect(source,r);
    }
    CGImageRelease(source);
    NSData *result=encodeJPEG(output);
    if(output)CGImageRelease(output);
    return result;
}
static NSData *writePages(NSArray<NSData*> *pages,NSString *kind,BOOL small){
    if(!pages.count)return nil;
    NSMutableData *out=[NSMutableData data];
    BOOL pdf=[kind isEqual:@"pdf"],ocr=[kind isEqual:@"txt"];
    if(!pdf&&!ocr&&!small)return pages.firstObject;
    CGDataConsumerRef sink=NULL;
    CGContextRef ctx=NULL;
    CGRect a4=CGRectMake(0,0,595.28,841.89);
    if(pdf){
        sink=CGDataConsumerCreateWithCFData((__bridge CFMutableDataRef)out);
        ctx=CGPDFContextCreate(sink,&a4,NULL);
        CGDataConsumerRelease(sink);
        if(!ctx)return nil;
    }
    BOOL ok=YES;
    for(NSData *bytes in pages)@autoreleasepool{
        CGImageRef img=decodeImage(bytes,small&&!ocr?1800:7200);
        if(!img){ok=NO;break;}
        if(ocr){
            VNRecognizeTextRequest *request=[VNRecognizeTextRequest new];
            request.recognitionLanguages=@[@"fr-FR",@"en-US"];
            request.recognitionLevel=VNRequestTextRecognitionLevelAccurate;
            VNImageRequestHandler *reader=[[VNImageRequestHandler alloc] initWithCGImage:img options:@{}];
            ok=[reader performRequests:@[request] error:nil];
            if(out.length)[out appendData:[@"\n" dataUsingEncoding:NSUTF8StringEncoding]];
            for(VNRecognizedTextObservation *line in request.results){
                NSString *text=[line topCandidates:1].firstObject.string;
                if(text)[out appendData:[[text stringByAppendingString:@"\n"] dataUsingEncoding:NSUTF8StringEncoding]];
            }
        }else if(pdf){
            CGSize size=CGSizeMake(CGImageGetWidth(img),CGImageGetHeight(img));
            CGRect box=size.width>size.height?CGRectMake(0,0,841.89,595.28):a4;
            NSData *bounds=[NSData dataWithBytes:&box length:sizeof box];
            CGPDFContextBeginPage(ctx,(__bridge CFDictionaryRef)@{(__bridge NSString*)kCGPDFContextMediaBox:bounds});
            CGContextDrawImage(ctx,fit(size,box),img);
            CGPDFContextEndPage(ctx);
        }else{
            NSData *jpg=encodeJPEG(img);
            if(jpg)[out appendData:jpg];
        }
        CGImageRelease(img);
        if(!ok)break;
    }
    if(ctx){CGPDFContextClose(ctx);CGContextRelease(ctx);}
    return ok&&out.length?out:nil;
}

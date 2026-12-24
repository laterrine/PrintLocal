#import <Cocoa/Cocoa.h>
int main(void) {
    @autoreleasepool {
        NSString *path=@"icon/Icône papier A4 aux couleurs CMJN.png";
        if(![NSFileManager.defaultManager fileExistsAtPath:path]){
            for(NSString *name in [NSFileManager.defaultManager contentsOfDirectoryAtPath:@"icon" error:nil]){
                if([name.pathExtension.lowercaseString isEqual:@"png"]){path=[@"icon" stringByAppendingPathComponent:name];break;}
            }
        }
        NSImage *source=[[NSImage alloc] initWithContentsOfFile:path];
        if(!source) return 1;
        for(NSNumber *size in @[@16,@32,@128,@256,@512])for(int scale=1;scale<=2;scale++){
            int n=size.intValue*scale;
            NSBitmapImageRep *image=[[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:n pixelsHigh:n bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:0 bitsPerPixel:0];
            [NSGraphicsContext saveGraphicsState];
            NSGraphicsContext *ctx=[NSGraphicsContext graphicsContextWithBitmapImageRep:image];
            ctx.imageInterpolation=NSImageInterpolationHigh;
            NSGraphicsContext.currentContext=ctx;
            [source drawInRect:NSMakeRect(0,0,n,n) fromRect:NSZeroRect operation:NSCompositingOperationSourceOver fraction:1.0];
            [NSGraphicsContext restoreGraphicsState];
            NSString *file=[NSString stringWithFormat:@".lab/Compact.iconset/icon_%@x%@%@.png",size,size,scale==2?@"@2x":@""];
            if(![[image representationUsingType:NSBitmapImageFileTypePNG properties:@{}] writeToFile:file atomically:YES])return 2;
        }
    }
}

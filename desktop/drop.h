// Let AppKit hand local URLs directly to the print queue.
@interface PrintView : WKWebView
@property BOOL acceptsFiles;
@property (copy) void (^importFiles)(NSArray<NSURL*> *);
@end

@implementation PrintView
-(NSDragOperation)draggingEntered:(id<NSDraggingInfo>)sender {
    if(!self.acceptsFiles || self.window.attachedSheet ||
       ![sender.draggingPasteboard availableTypeFromArray:@[NSPasteboardTypeFileURL]])return NSDragOperationNone;
    [self evaluateJavaScript:@"el('printWork').classList.add('dropping')" completionHandler:nil];
    return NSDragOperationCopy;
}
-(NSDragOperation)draggingUpdated:(id<NSDraggingInfo>)sender {
    return self.acceptsFiles && !self.window.attachedSheet &&
        [sender.draggingPasteboard availableTypeFromArray:@[NSPasteboardTypeFileURL]] &&
        (sender.draggingSourceOperationMask & (NSDragOperationCopy|NSDragOperationGeneric))
        ? NSDragOperationCopy : NSDragOperationNone;
}
-(void)draggingExited:(id<NSDraggingInfo>)sender {
    [self evaluateJavaScript:@"el('printWork').classList.remove('dropping')" completionHandler:nil];
}
-(BOOL)prepareForDragOperation:(id<NSDraggingInfo>)sender {return self.acceptsFiles && !self.window.attachedSheet;}
-(BOOL)performDragOperation:(id<NSDraggingInfo>)sender {
    [self draggingExited:sender];
    if(!self.acceptsFiles || self.window.attachedSheet)return NO;
    NSArray *urls=[sender.draggingPasteboard readObjectsForClasses:@[NSURL.class]
        options:@{NSPasteboardURLReadingFileURLsOnlyKey:@YES}];
    if(!urls.count)return NO;
    self.importFiles(urls);
    return YES;
}
@end

#ifdef CHECK_UI
@interface TestDrag : NSObject
@property NSPasteboard *draggingPasteboard;
@end
@implementation TestDrag
@end
#endif

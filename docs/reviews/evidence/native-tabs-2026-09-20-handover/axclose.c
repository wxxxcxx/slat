// Close a specific Finder window by matching its AXTitle and pressing AXCloseButton.
#include <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
static CFTypeRef attr(AXUIElementRef e, CFStringRef n){CFTypeRef v=NULL;if(AXUIElementCopyAttributeValue(e,n,&v)!=kAXErrorSuccess)return NULL;return v;}
static void cfstr(CFTypeRef v,char*b,size_t n){b[0]=0;if(v&&CFGetTypeID(v)==CFStringGetTypeID())CFStringGetCString((CFStringRef)v,b,n,kCFStringEncodingUTF8);}
int main(int argc,char**argv){
  if(argc<3){fprintf(stderr,"usage: axclose <pid> <title>\n");return 2;}
  int pid=atoi(argv[1]); const char*want=argv[2];
  AXUIElementRef app=AXUIElementCreateApplication(pid);
  CFTypeRef wins=attr(app,kAXWindowsAttribute);
  CFIndex n=wins?CFArrayGetCount((CFArrayRef)wins):0;
  for(CFIndex i=0;i<n;i++){
    AXUIElementRef w=(AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)wins,i);
    char t[256]; cfstr(attr(w,kAXTitleAttribute),t,sizeof t);
    if(strcmp(t,want)!=0) continue;
    CFTypeRef pos=attr(w,kAXPositionAttribute); CGPoint p={0,0};
    if(pos&&CFGetTypeID(pos)==AXValueGetTypeID())AXValueGetValue((AXValueRef)pos,kAXValueCGPointType,&p);
    printf("found title=\"%s\" at (%.0f,%.0f)\n",t,p.x,p.y);
    AXUIElementRef btn=NULL;
    if(AXUIElementCopyAttributeValue(w,kAXCloseButtonAttribute,(CFTypeRef*)&btn)!=kAXErrorSuccess||!btn){printf("no close button\n");return 3;}
    AXError e=AXUIElementPerformAction(btn,kAXPressAction);
    printf("press close: %d (%s)\n",(int)e,e==kAXErrorSuccess?"ok":"fail");
    return e==kAXErrorSuccess?0:4;
  }
  printf("no window titled \"%s\"\n",want); return 5;
}

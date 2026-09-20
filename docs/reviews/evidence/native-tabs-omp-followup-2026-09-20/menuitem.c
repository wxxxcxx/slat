// Press a menu-bar item by title (Window submenu or top-level) for a pid.
#include <ApplicationServices/ApplicationServices.h>
#include <stdio.h>
#include <string.h>
static CFTypeRef attr(AXUIElementRef e, CFStringRef n){CFTypeRef v=NULL;if(AXUIElementCopyAttributeValue(e,n,&v)!=kAXErrorSuccess)return NULL;return v;}
static void cfstr(CFTypeRef v,char*b,size_t n){b[0]=0;if(v&&CFGetTypeID(v)==CFStringGetTypeID())CFStringGetCString((CFStringRef)v,b,n,kCFStringEncodingUTF8);}
static int press_matching(AXUIElementRef root, const char*want, int depth){
  if(depth>6) return 0;
  char title[256]; cfstr(attr(root,kAXTitleAttribute),title,sizeof title);
  char role[128]; cfstr(attr(root,kAXRoleAttribute),role,sizeof role);
  if(strcmp(title,want)==0 && strstr(role,"MenuItem")){
    AXError e=AXUIElementPerformAction(root,kAXPressAction);
    printf("pressed '%s' (%s) -> %d\n",title,role,(int)e);
    return e==kAXErrorSuccess?1:0;
  }
  CFTypeRef kids=attr(root,kAXChildrenAttribute);
  if(kids&&CFGetTypeID(kids)==CFArrayGetTypeID()){
    CFIndex n=CFArrayGetCount((CFArrayRef)kids);
    for(CFIndex i=0;i<n;i++){
      if(press_matching((AXUIElementRef)CFArrayGetValueAtIndex((CFArrayRef)kids,i),want,depth+1)) return 1;
    }
  }
  return 0;
}
int main(int argc,char**argv){
  if(argc<3){fprintf(stderr,"usage: menuitem <pid> <title>\n");return 2;}
  int pid=atoi(argv[1]);
  AXUIElementRef app=AXUIElementCreateApplication(pid);
  CFTypeRef bar=attr(app,kAXMenuBarAttribute);
  if(!bar){printf("no menu bar\n");return 3;}
  if(!press_matching((AXUIElementRef)bar,argv[2],0)){printf("not found: %s\n",argv[2]);return 4;}
  return 0;
}

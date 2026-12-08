#include "fc_scsitask.h"
#include <CoreFoundation/CoreFoundation.h>
#include <mach/mach.h>
#include <IOKit/IOKitLib.h>
#include <IOKit/IOCFPlugIn.h>
#include <IOKit/scsi/SCSITaskLib.h>
#include <string.h>
#include <stdlib.h>

struct fc_scsi_device {
    IOCFPlugInInterface **plugin;
    SCSITaskDeviceInterface **iface;
};

static void copy_string_prop(io_service_t svc, CFStringRef key, char *dst, size_t cap) {
    dst[0] = 0;
    CFTypeRef v = IORegistryEntrySearchCFProperty(svc, kIOServicePlane, key, kCFAllocatorDefault,
                                                  kIORegistryIterateRecursively | kIORegistryIterateParents);
    if (!v) return;
    if (CFGetTypeID(v) == CFStringGetTypeID()) CFStringGetCString(v, dst, (CFIndex)cap, kCFStringEncodingASCII);
    CFRelease(v);
}

static int add_matches(const char *category, fc_scsi_device_info *out, int n, int max) {
    CFMutableDictionaryRef match = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFMutableDictionaryRef sub = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFStringRef cat = CFStringCreateWithCString(NULL, category, kCFStringEncodingASCII);
    CFDictionarySetValue(sub, CFSTR(kIOPropertySCSITaskDeviceCategory), cat);
    CFDictionarySetValue(match, CFSTR(kIOPropertyMatchKey), sub);
    CFRelease(sub); CFRelease(cat);
    io_iterator_t it = 0;
    if (IOServiceGetMatchingServices(MACH_PORT_NULL, match, &it) != KERN_SUCCESS) return n;
    io_service_t svc;
    while (n < max && (svc = IOIteratorNext(it))) {
        fc_scsi_device_info *d = &out[n];
        memset(d, 0, sizeof *d);
        IORegistryEntryGetRegistryEntryID(svc, &d->registry_id);
        copy_string_prop(svc, CFSTR("Vendor Identification"), d->vendor, sizeof d->vendor);
        copy_string_prop(svc, CFSTR("Product Identification"), d->product, sizeof d->product);
        copy_string_prop(svc, CFSTR("Product Revision Level"), d->revision, sizeof d->revision);
        CFTypeRef t = IORegistryEntrySearchCFProperty(svc, kIOServicePlane, CFSTR("Peripheral Device Type"), NULL,
                                                      kIORegistryIterateRecursively | kIORegistryIterateParents);
        if (t) { int v = 0; CFNumberGetValue(t, kCFNumberIntType, &v); d->peripheral_type = (uint8_t)v; CFRelease(t); }
        IOObjectRelease(svc);
        n++;
    }
    IOObjectRelease(it);
    return n;
}

int fc_scsi_enumerate(fc_scsi_device_info *out, int max) {
    int n = add_matches(kIOPropertySCSITaskUserClientDevice, out, 0, max);
    return add_matches(kIOPropertySCSITaskAuthoringDevice, out, n, max);
}

fc_scsi_device *fc_scsi_open(uint64_t registry_id, int32_t *err) {
    io_service_t svc = IOServiceGetMatchingService(MACH_PORT_NULL, IORegistryEntryIDMatching(registry_id));
    if (!svc) { if (err) *err = kIOReturnNotFound; return NULL; }
    IOCFPlugInInterface **plugin = NULL; SInt32 score = 0;
    IOReturn r = IOCreatePlugInInterfaceForService(svc, kIOSCSITaskDeviceUserClientTypeID, kIOCFPlugInInterfaceID, &plugin, &score);
    IOObjectRelease(svc);
    if (r != kIOReturnSuccess || !plugin) { if (err) *err = r; return NULL; }
    SCSITaskDeviceInterface **iface = NULL;
    HRESULT h = (*plugin)->QueryInterface(plugin, CFUUIDGetUUIDBytes(kIOSCSITaskDeviceInterfaceID), (LPVOID *)&iface);
    if (h != S_OK || !iface) { IODestroyPlugInInterface(plugin); if (err) *err = kIOReturnUnsupported; return NULL; }
    r = (*iface)->ObtainExclusiveAccess(iface);
    if (r != kIOReturnSuccess) { (*iface)->Release(iface); IODestroyPlugInInterface(plugin); if (err) *err = r; return NULL; }
    fc_scsi_device *dev = calloc(1, sizeof *dev);
    dev->plugin = plugin; dev->iface = iface;
    if (err) *err = 0;
    return dev;
}

void fc_scsi_close(fc_scsi_device *dev) {
    if (!dev) return;
    (*dev->iface)->ReleaseExclusiveAccess(dev->iface);
    (*dev->iface)->Release(dev->iface);
    IODestroyPlugInInterface(dev->plugin);
    free(dev);
}

int32_t fc_scsi_execute(fc_scsi_device *dev, const uint8_t *cdb, uint8_t cdb_len,
                        void *buffer, uint64_t length, fc_scsi_direction dir,
                        uint32_t timeout_ms, fc_scsi_result *result) {
    memset(result, 0, sizeof *result);
    SCSITaskInterface **task = (*dev->iface)->CreateSCSITask(dev->iface);
    if (!task) return result->io_return = kIOReturnNoMemory;
    uint8_t cdbCopy[16] = {0};
    memcpy(cdbCopy, cdb, cdb_len > 16 ? 16 : cdb_len);
    (*task)->SetCommandDescriptorBlock(task, cdbCopy, cdb_len);
    IOVirtualRange range = { (IOVirtualAddress)buffer, (IOByteCount)length };
    UInt8 xfer = dir == FC_DIR_IN ? kSCSIDataTransfer_FromTargetToInitiator
               : dir == FC_DIR_OUT ? kSCSIDataTransfer_FromInitiatorToTarget : kSCSIDataTransfer_NoDataTransfer;
    (*task)->SetScatterGatherEntries(task, length ? &range : NULL, length ? 1 : 0, length, xfer);
    (*task)->SetTimeoutDuration(task, timeout_ms);
    SCSI_Sense_Data sense; SCSITaskStatus status = kSCSITaskStatus_No_Status; UInt64 moved = 0;
    memset(&sense, 0, sizeof sense);
    IOReturn r = (*task)->ExecuteTaskSync(task, &sense, &status, &moved);
    SCSIServiceResponse resp = kSCSIServiceResponse_Request_In_Process;
    (*task)->GetSCSIServiceResponse(task, &resp);
    result->io_return = r;
    result->task_status = (uint8_t)status;
    result->service_response = (uint8_t)resp;
    result->transferred = moved;
    memcpy(result->sense, &sense, sizeof sense < sizeof result->sense ? sizeof sense : sizeof result->sense);
    (*task)->Release(task);
    return r;
}

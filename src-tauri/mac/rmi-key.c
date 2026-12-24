// Keeps the key of RMI's vault in the login keychain. macOS remembers who may read it by the
// exact build of a program, so RMI itself had to ask for the Mac password after every update.
// This program never changes: `rmi-key` next to this file is the built one, and a new build of
// it means one more password window for everybody. See docs/mac-signing.md.
//
//   rmi-key get   prints the key
//   rmi-key set   reads the key from stdin
//
// Exit codes: 0 done, 1 no key or no keychain, 2 not started by RMI. It never opens a window.

#include <Security/Security.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#ifndef CALLER
#define CALLER                                                                                     \
    "identifier \"com.kingicycreamprojects.robloxmultiinstance\" and certificate leaf = "          \
    "H\"ddfc044bff1bc8890d54bddb5e414797337ebebb\""
#endif
#ifndef SERVICE
#define SERVICE "com.kingicycreamprojects.robloxmultiinstance.key"
#endif

// The program that started this one is RMI, signed with RMI's certificate and unchanged.
static int rmi_asks(void) {
    pid_t parent = getppid();
    CFNumberRef pid = CFNumberCreate(NULL, kCFNumberIntType, &parent);
    CFTypeRef k[] = {kSecGuestAttributePid}, v[] = {pid};
    CFDictionaryRef who = CFDictionaryCreate(NULL, k, v, 1, &kCFTypeDictionaryKeyCallBacks,
                                             &kCFTypeDictionaryValueCallBacks);
    SecCodeRef code = NULL;
    SecRequirementRef rule = NULL;
    return SecCodeCopyGuestWithAttributes(NULL, who, kSecCSDefaultFlags, &code) == errSecSuccess &&
           SecRequirementCreateWithString(CFSTR(CALLER), kSecCSDefaultFlags, &rule) ==
               errSecSuccess &&
           SecCodeCheckValidity(code, kSecCSDefaultFlags, rule) == errSecSuccess;
}

static CFMutableDictionaryRef item(void) {
    CFMutableDictionaryRef d = CFDictionaryCreateMutable(NULL, 0, &kCFTypeDictionaryKeyCallBacks,
                                                         &kCFTypeDictionaryValueCallBacks);
    CFDictionarySetValue(d, kSecClass, kSecClassGenericPassword);
    CFDictionarySetValue(d, kSecAttrService, CFSTR(SERVICE));
    CFDictionarySetValue(d, kSecAttrAccount, CFSTR("device-key"));
    return d;
}

static int get(void) {
    CFMutableDictionaryRef d = item();
    CFDictionarySetValue(d, kSecReturnData, kCFBooleanTrue);
    CFTypeRef key = NULL;
    if (SecItemCopyMatching(d, &key) != errSecSuccess || !key) return 1;
    size_t n = (size_t)CFDataGetLength(key);
    return fwrite(CFDataGetBytePtr(key), 1, n, stdout) == n && fflush(stdout) == 0 ? 0 : 1;
}

static int set(void) {
    UInt8 b[256];
    size_t n = fread(b, 1, sizeof b, stdin);
    if (n == 0 || n == sizeof b) return 1;
    CFDataRef key = CFDataCreate(NULL, b, (CFIndex)n);
    memset_s(b, sizeof b, 0, sizeof b);
    CFMutableDictionaryRef d = item(), new = CFDictionaryCreateMutable(
                                           NULL, 0, &kCFTypeDictionaryKeyCallBacks,
                                           &kCFTypeDictionaryValueCallBacks);
    CFDictionarySetValue(new, kSecValueData, key);
    OSStatus s = SecItemUpdate(d, new);
    if (s == errSecItemNotFound) {
        CFDictionarySetValue(d, kSecValueData, key);
        CFDictionarySetValue(d, kSecAttrLabel, CFSTR("Roblox Multi Instance vault key"));
        s = SecItemAdd(d, NULL);
    }
    return s == errSecSuccess ? 0 : 1;
}

int main(int argc, char **argv) {
    if (argc != 2) return 1;
    if (!rmi_asks()) return 2;
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    SecKeychainSetUserInteractionAllowed(false);
    if (!strcmp(argv[1], "get")) return get();
    if (!strcmp(argv[1], "set")) return set();
    return 1;
}

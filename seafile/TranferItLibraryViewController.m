#import "TranferItLibraryViewController.h"
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

#pragma mark - WebDAV listing

@interface TranferItItem : NSObject
@property (nonatomic, copy) NSString *href;
@property (nonatomic, copy) NSString *name;
@property (nonatomic, strong) NSURL *url;
@property (nonatomic) BOOL directory;
@end
@implementation TranferItItem
@end

@interface TranferItListing : NSObject <NSXMLParserDelegate>
@property (nonatomic, strong) NSMutableArray<TranferItItem *> *items;
@property (nonatomic, strong) TranferItItem *item;
@property (nonatomic, strong) NSMutableString *text;
@property (nonatomic, copy) NSString *element;
@property (nonatomic) BOOL multistatus;
@end

@implementation TranferItListing
- (void)parser:(NSXMLParser *)parser didStartElement:(NSString *)element namespaceURI:(NSString *)uri
 qualifiedName:(NSString *)name attributes:(NSDictionary *)attributes
{
    if (![uri isEqualToString:@"DAV:"]) return;
    if ([element isEqualToString:@"multistatus"]) {
        self.multistatus = YES;
        self.items = [NSMutableArray array];
    } else if ([element isEqualToString:@"response"]) {
        self.item = [TranferItItem new];
    } else if ([element isEqualToString:@"href"] && self.item && !self.item.href) {
        self.element = element;
        self.text = [NSMutableString string];
    } else if ([element isEqualToString:@"collection"]) {
        self.item.directory = YES;
    }
}

- (void)parser:(NSXMLParser *)parser foundCharacters:(NSString *)string
{
    [self.text appendString:string];
}

- (void)parser:(NSXMLParser *)parser didEndElement:(NSString *)element namespaceURI:(NSString *)uri
 qualifiedName:(NSString *)name
{
    if (![uri isEqualToString:@"DAV:"]) return;
    if ([element isEqualToString:self.element]) {
        self.item.href = [self.text stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet];
        self.element = nil;
        self.text = nil;
    } else if ([element isEqualToString:@"response"]) {
        if (self.item.href.length) [self.items addObject:self.item];
        self.item = nil;
    }
}
@end

static NSURLComponents *TranferItParts(NSURL *url)
{
    return [NSURLComponents componentsWithURL:url resolvingAgainstBaseURL:YES];
}

static NSNumber *TranferItPort(NSURLComponents *url)
{
    return url.port ?: ([url.scheme.lowercaseString isEqualToString:@"https"] ? @443 : @80);
}

static BOOL TranferItSameOrigin(NSURLComponents *candidate, NSURLComponents *server)
{
    return candidate.host.length && !candidate.user && !candidate.password &&
        [candidate.host.lowercaseString isEqualToString:server.host.lowercaseString] &&
        [candidate.scheme.lowercaseString isEqualToString:server.scheme.lowercaseString] &&
        [TranferItPort(candidate) isEqual:TranferItPort(server)];
}

#pragma mark - Connection

@interface TranferItDAV : NSObject <NSURLSessionTaskDelegate>
@property (nonatomic, readonly) NSURL *server;
@property (nonatomic, readonly) NSString *username;
- (instancetype)initWithServer:(NSURL *)url username:(NSString *)username password:(NSString *)password;
- (void)list:(NSURL *)folder completion:(void (^)(NSArray<TranferItItem *> *, NSString *))completion;
- (void)download:(TranferItItem *)item completion:(void (^)(NSURL *, NSString *))completion;
- (void)upload:(NSURL *)file into:(NSURL *)folder completion:(void (^)(NSString *))completion;
@end

@implementation TranferItDAV {
    NSString *_authorization;
    NSURLSession *_session;
}

- (instancetype)initWithServer:(NSURL *)url username:(NSString *)username password:(NSString *)password
{
    self = [super init];
    if (self) {
        NSURLComponents *parts = TranferItParts(url);
        if (![parts.percentEncodedPath hasSuffix:@"/"]) {
            parts.percentEncodedPath = [parts.percentEncodedPath stringByAppendingString:@"/"];
        }
        _server = parts.URL;
        _username = [username copy];
        NSData *credentials = [[NSString stringWithFormat:@"%@:%@", username, password] dataUsingEncoding:NSUTF8StringEncoding];
        _authorization = [@"Basic " stringByAppendingString:[credentials base64EncodedStringWithOptions:0]];
        NSURLSessionConfiguration *configuration = NSURLSessionConfiguration.ephemeralSessionConfiguration;
        configuration.URLCredentialStorage = nil;
        configuration.HTTPShouldSetCookies = NO;
        configuration.timeoutIntervalForRequest = 20;
        _session = [NSURLSession sessionWithConfiguration:configuration];
    }
    return self;
}

- (void)dealloc
{
    [_session invalidateAndCancel];
}

- (NSMutableURLRequest *)request:(NSURL *)url method:(NSString *)method
{
    NSMutableURLRequest *request = [NSMutableURLRequest requestWithURL:url];
    request.HTTPMethod = method;
    [request setValue:_authorization forHTTPHeaderField:@"Authorization"];
    return request;
}

- (void)URLSession:(NSURLSession *)session task:(NSURLSessionTask *)task
 willPerformHTTPRedirection:(NSHTTPURLResponse *)response newRequest:(NSURLRequest *)request
 completionHandler:(void (^)(NSURLRequest *))completionHandler
{
    // Use the actual server URL and keep the password scoped to that origin.
    completionHandler(nil);
}

- (NSString *)messageForResponse:(NSHTTPURLResponse *)response error:(NSError *)error
{
    if ([error.domain isEqualToString:NSURLErrorDomain] &&
        (error.code == NSURLErrorServerCertificateUntrusted ||
         error.code == NSURLErrorServerCertificateHasUnknownRoot ||
         error.code == NSURLErrorServerCertificateHasBadDate ||
         error.code == NSURLErrorSecureConnectionFailed)) {
        return NSLocalizedString(@"Không xác minh được HTTPS. Hãy kiểm tra địa chỉ và tin cậy chứng chỉ LAN của TranferIt trên iPhone.", nil);
    }
    if (error) return error.localizedDescription;
    switch (response.statusCode) {
        case 401: return NSLocalizedString(@"Tên đăng nhập hoặc mật khẩu không đúng.", nil);
        case 403: return NSLocalizedString(@"Máy chủ từ chối thao tác. Hãy kiểm tra quyền của thư mục chia sẻ.", nil);
        case 405: return NSLocalizedString(@"Địa chỉ này không hỗ trợ thao tác WebDAV. Hãy kiểm tra URL và quyền Chỉ đọc của thư mục.", nil);
        case 412: return NSLocalizedString(@"Đã có tệp cùng tên. Hãy đổi tên tệp trước khi tải lên.", nil);
        default:
            return [NSString stringWithFormat:NSLocalizedString(@"Máy chủ trả về HTTP %ld. Hãy kiểm tra địa chỉ TranferIt.", nil), (long)response.statusCode];
    }
}

- (void)list:(NSURL *)folder completion:(void (^)(NSArray<TranferItItem *> *, NSString *))completion
{
    NSMutableURLRequest *request = [self request:folder method:@"PROPFIND"];
    [request setValue:@"1" forHTTPHeaderField:@"Depth"];
    [request setValue:@"application/xml; charset=utf-8" forHTTPHeaderField:@"Content-Type"];
    request.HTTPBody = [@"<d:propfind xmlns:d=\"DAV:\"><d:prop><d:resourcetype/></d:prop></d:propfind>" dataUsingEncoding:NSUTF8StringEncoding];

    NSURLSessionDataTask *task = [_session dataTaskWithRequest:request completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
        NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
        if (error || http.statusCode != 207) {
            completion(nil, [self messageForResponse:http error:error]);
            return;
        }
        TranferItListing *listing = [TranferItListing new];
        NSXMLParser *parser = [[NSXMLParser alloc] initWithData:data];
        parser.shouldProcessNamespaces = YES;
        parser.shouldResolveExternalEntities = NO;
        parser.delegate = listing;
        if (![parser parse] || !listing.multistatus) {
            completion(nil, NSLocalizedString(@"Máy chủ trả về danh sách WebDAV không hợp lệ.", nil));
            return;
        }

        NSURLComponents *parent = TranferItParts(folder);
        NSMutableArray *items = [NSMutableArray array];
        for (TranferItItem *item in listing.items) {
            NSURL *resolved = [NSURL URLWithString:item.href relativeToURL:folder].absoluteURL;
            NSURLComponents *parts = TranferItParts(resolved);
            NSString *path = parts.percentEncodedPath;
            if (!TranferItSameOrigin(parts, parent) || parts.fragment || parts.query ||
                ![path hasPrefix:parent.percentEncodedPath]) continue;
            NSString *child = [path substringFromIndex:parent.percentEncodedPath.length];
            if ([child hasSuffix:@"/"]) child = [child substringToIndex:child.length - 1];
            NSString *name = child.stringByRemovingPercentEncoding;
            if (!name.length || [name containsString:@"/"] || [name containsString:@"\\"] ||
                [name isEqualToString:@"."] || [name isEqualToString:@".."]) continue;
            if (item.directory && ![path hasSuffix:@"/"]) {
                parts.percentEncodedPath = [path stringByAppendingString:@"/"];
            }
            item.name = name;
            item.url = parts.URL;
            [items addObject:item];
        }
        [items sortUsingComparator:^NSComparisonResult(TranferItItem *first, TranferItItem *second) {
            if (first.directory != second.directory) return first.directory ? NSOrderedAscending : NSOrderedDescending;
            return [first.name localizedStandardCompare:second.name];
        }];
        completion(items, nil);
    }];
    task.delegate = self;
    [task resume];
}

- (void)download:(TranferItItem *)item completion:(void (^)(NSURL *, NSString *))completion
{
    NSURLSessionDownloadTask *task = [_session downloadTaskWithRequest:[self request:item.url method:@"GET"]
        completionHandler:^(NSURL *location, NSURLResponse *response, NSError *error) {
            NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
            if (error || http.statusCode != 200) {
                completion(nil, [self messageForResponse:http error:error]);
                return;
            }
            NSFileManager *files = NSFileManager.defaultManager;
            NSURL *directory = [[NSURL fileURLWithPath:NSTemporaryDirectory() isDirectory:YES]
                URLByAppendingPathComponent:NSUUID.UUID.UUIDString isDirectory:YES];
            NSURL *destination = [directory URLByAppendingPathComponent:item.name isDirectory:NO];
            NSError *fileError = nil;
            if (![files createDirectoryAtURL:directory withIntermediateDirectories:NO attributes:nil error:&fileError] ||
                ![files moveItemAtURL:location toURL:destination error:&fileError]) {
                [files removeItemAtURL:directory error:nil];
                completion(nil, fileError.localizedDescription);
                return;
            }
            completion(destination, nil);
        }];
    task.delegate = self;
    [task resume];
}

- (void)upload:(NSURL *)file into:(NSURL *)folder completion:(void (^)(NSString *))completion
{
    BOOL accessing = [file startAccessingSecurityScopedResource];
    NSURL *target = [folder URLByAppendingPathComponent:file.lastPathComponent isDirectory:NO];
    NSMutableURLRequest *request = [self request:target method:@"PUT"];
    [request setValue:@"*" forHTTPHeaderField:@"If-None-Match"];
    [request setValue:@"application/octet-stream" forHTTPHeaderField:@"Content-Type"];
    NSURLSessionUploadTask *task = [_session uploadTaskWithRequest:request fromFile:file
        completionHandler:^(NSData *data, NSURLResponse *response, NSError *error) {
            if (accessing) [file stopAccessingSecurityScopedResource];
            NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
            completion(!error && http.statusCode >= 200 && http.statusCode < 300 ? nil :
                       [self messageForResponse:http error:error]);
        }];
    task.delegate = self;
    [task resume];
}
@end

#pragma mark - Library

@interface TranferItLibraryViewController () <UIDocumentPickerDelegate>
@property (nonatomic, strong) TranferItDAV *dav;
@property (nonatomic, strong) NSURL *folder;
@property (nonatomic, copy) NSArray<TranferItItem *> *items;
@property (nonatomic) BOOL busy;
@end

@implementation TranferItLibraryViewController

- (instancetype)initWithServer:(NSURL *)server username:(NSString *)username password:(NSString *)password
{
    TranferItDAV *dav = [[TranferItDAV alloc] initWithServer:server username:username password:password];
    return [self initWithDAV:dav folder:dav.server title:@"TranferIt"];
}

- (instancetype)initWithDAV:(TranferItDAV *)dav folder:(NSURL *)folder title:(NSString *)title
{
    self = [super initWithStyle:UITableViewStyleInsetGrouped];
    if (self) {
        _dav = dav;
        _folder = folder;
        self.title = title;
    }
    return self;
}

- (void)viewDidLoad
{
    [super viewDidLoad];
    self.refreshControl = [UIRefreshControl new];
    [self.refreshControl addTarget:self action:@selector(loadFolder) forControlEvents:UIControlEventValueChanged];
    if (![self.folder.path isEqualToString:@"/"] && self.folder.path.length) {
        self.navigationItem.rightBarButtonItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemAdd
            target:self action:@selector(chooseFile)];
        self.navigationItem.rightBarButtonItem.accessibilityLabel = NSLocalizedString(@"Tải tệp lên", nil);
    }
    [self loadFolder];
}

- (void)setBusy:(BOOL)busy
{
    _busy = busy;
    self.navigationItem.rightBarButtonItem.enabled = !busy && self.items != nil;
    if (busy) [self.refreshControl beginRefreshing];
    else [self.refreshControl endRefreshing];
}

- (void)showError:(NSString *)message returnToPrevious:(BOOL)goBack
{
    UIAlertController *alert = [UIAlertController alertControllerWithTitle:@"TranferIt" message:message preferredStyle:UIAlertControllerStyleAlert];
    [alert addAction:[UIAlertAction actionWithTitle:@"OK" style:UIAlertActionStyleDefault handler:^(UIAlertAction *action) {
        if (goBack) [self.navigationController popViewControllerAnimated:YES];
    }]];
    [self presentViewController:alert animated:YES completion:nil];
}

- (void)loadFolder
{
    if (self.busy) return;
    self.busy = YES;
    [self.dav list:self.folder completion:^(NSArray<TranferItItem *> *items, NSString *error) {
        dispatch_async(dispatch_get_main_queue(), ^{
            if (items) {
                self.items = items;
                [self.tableView reloadData];
                if ([self.folder isEqual:self.dav.server]) {
                    NSUserDefaults *settings = NSUserDefaults.standardUserDefaults;
                    [settings setObject:self.folder.absoluteString forKey:@"TranferItServer"];
                    [settings setObject:self.dav.username forKey:@"TranferItUsername"];
                }
            }
            self.busy = NO;
            if (error && self.view.window && self.navigationController.topViewController == self)
                [self showError:error returnToPrevious:self.items == nil];
        });
    }];
}

- (NSInteger)tableView:(UITableView *)tableView numberOfRowsInSection:(NSInteger)section
{
    return self.items.count;
}

- (NSString *)tableView:(UITableView *)tableView titleForFooterInSection:(NSInteger)section
{
    return self.items && !self.items.count ? NSLocalizedString(@"Thư mục trống", nil) : nil;
}

- (UITableViewCell *)tableView:(UITableView *)tableView cellForRowAtIndexPath:(NSIndexPath *)path
{
    UITableViewCell *cell = [tableView dequeueReusableCellWithIdentifier:@"file"];
    if (!cell) cell = [[UITableViewCell alloc] initWithStyle:UITableViewCellStyleDefault reuseIdentifier:@"file"];
    TranferItItem *item = self.items[path.row];
    UIListContentConfiguration *content = cell.defaultContentConfiguration;
    content.text = item.name;
    content.image = [UIImage systemImageNamed:item.directory ? @"folder" : @"doc"];
    cell.contentConfiguration = content;
    cell.accessoryType = UITableViewCellAccessoryDisclosureIndicator;
    return cell;
}

- (void)tableView:(UITableView *)tableView didSelectRowAtIndexPath:(NSIndexPath *)path
{
    [tableView deselectRowAtIndexPath:path animated:YES];
    if (self.busy) return;
    TranferItItem *item = self.items[path.row];
    if (item.directory) {
        TranferItLibraryViewController *next = [[TranferItLibraryViewController alloc] initWithDAV:self.dav folder:item.url title:item.name];
        [self.navigationController pushViewController:next animated:YES];
        return;
    }
    self.busy = YES;
    [self.dav download:item completion:^(NSURL *file, NSString *error) {
        dispatch_async(dispatch_get_main_queue(), ^{
            self.busy = NO;
            if (!self.view.window || self.navigationController.topViewController != self) {
                if (file) [NSFileManager.defaultManager removeItemAtURL:file.URLByDeletingLastPathComponent error:nil];
                return;
            }
            if (error) {
                [self showError:error returnToPrevious:NO];
                return;
            }
            UIActivityViewController *sheet = [[UIActivityViewController alloc] initWithActivityItems:@[file] applicationActivities:nil];
            sheet.popoverPresentationController.sourceView = self.view;
            sheet.popoverPresentationController.sourceRect = [tableView rectForRowAtIndexPath:path];
            sheet.completionWithItemsHandler = ^(UIActivityType type, BOOL completed, NSArray *items, NSError *activityError) {
                [NSFileManager.defaultManager removeItemAtURL:file.URLByDeletingLastPathComponent error:nil];
            };
            [self presentViewController:sheet animated:YES completion:nil];
        });
    }];
}

- (void)chooseFile
{
    UIDocumentPickerViewController *picker = [[UIDocumentPickerViewController alloc] initForOpeningContentTypes:@[UTTypeData] asCopy:NO];
    picker.delegate = self;
    [self presentViewController:picker animated:YES completion:nil];
}

- (void)documentPicker:(UIDocumentPickerViewController *)controller didPickDocumentsAtURLs:(NSArray<NSURL *> *)urls
{
    NSURL *file = urls.firstObject;
    if (!file || self.busy) return;
    self.busy = YES;
    [self.dav upload:file into:self.folder completion:^(NSString *error) {
        dispatch_async(dispatch_get_main_queue(), ^{
            self.busy = NO;
            if (!self.view.window || self.navigationController.topViewController != self) return;
            if (error) [self showError:error returnToPrevious:NO];
            else [self loadFolder];
        });
    }];
}
@end

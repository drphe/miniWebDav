//
//  SeafAccountViewController.m
//  seafile
//
//  Created by Wang Wei on 1/12/13.
//  Copyright (c) 2012 Seafile Ltd. All rights reserved.
//

#import "SeafAppDelegate.h"
#import "SeafAccountViewController.h"
#import "SeafShibbolethViewController.h"
#import "SeafStorage.h"
#import "UIViewController+Extend.h"
#import "SVProgressHUD.h"
#import "SeafRepos.h"
#import "SecurityUtilities.h"
#import "UIViewController+Extend.h"
#import "Debug.h"
#import <openssl/x509.h>
#import "SeafPrivacyPolicyViewController.h"
#import "SeafDataTaskManager.h"
#import "SeafAccountTaskQueue.h"
#import "SeafTheme.h"
#import "SeafNavigationBarStyler.h"
#import "TranferItLibraryViewController.h"


#define HTTP @"http://"
#define HTTPS @"https://"

@interface SeafAccountViewController ()<SeafLoginDelegate, UITextFieldDelegate>
@property (strong, nonatomic) IBOutlet UITextField *serverTextField;
@property (strong, nonatomic) IBOutlet UITextField *usernameTextField;
@property (strong, nonatomic) IBOutlet UITextField *passwordTextField;
@property (strong, nonatomic) IBOutlet UIButton *loginButton;
@property (weak, nonatomic)   IBOutlet NSLayoutConstraint *loginBtnTopConstraint;
@property (weak, nonatomic)   IBOutlet UILabel *prefixLabel;
@property (strong, nonatomic) IBOutlet UISwitch *httpsSwitch;
@property (strong, nonatomic) IBOutlet UILabel *httpsLabel;
@property (weak, nonatomic) IBOutlet UIButton *privacyPolicyButton;
@property (strong, nonatomic) UISegmentedControl *serverType;
@property StartViewController *startController;
@property SeafConnection *connection;
@property int type;
@end

@implementation SeafAccountViewController
@synthesize loginButton;
@synthesize serverTextField;
@synthesize usernameTextField;
@synthesize passwordTextField;
@synthesize startController;
@synthesize connection;
@synthesize type;

// Initializes a new instance of the view controller with necessary parameters.
- (id)initWithController:(StartViewController *)controller connection: (SeafConnection *)conn type:(int)atype
{
    if (self = [super initWithAutoPlatformNibName]) {
        self.startController = controller;
        self.connection = conn;
        self.type = atype;
    }
    return self;
}

// Action for cancel button, dismissing progress HUD and view controller.
- (IBAction)cancel:(id)sender
{
    connection.loginDelegate = nil;
    [SVProgressHUD dismiss];
    [self dismissViewControllerAnimated:YES completion:nil];
}

// Helper method to replace a prefix in a string with a target string.
- (NSString *)replaceString:(NSString *)str prefix:(NSString *)prefix withString:(NSString *)target
{
    if ([str hasPrefix:prefix]) {
        return [str stringByReplacingOccurrencesOfString:prefix withString:target options:0 range:NSMakeRange(0, prefix.length)];
    } else {
        return str;
    }
}

- (IBAction)httpsSwitchFlip:(id)sender
{
    NSString *desiredPrefix = _httpsSwitch.on ? @"https://" : @"http://";
    
    if (![self.prefixLabel.text hasPrefix:desiredPrefix]) {
        self.prefixLabel.text = desiredPrefix;
    }
}

- (IBAction)shibboleth:(id)sender
{
    NSString *url = [NSString stringWithFormat:@"%@%@",self.prefixLabel.text,serverTextField.text];
    
    // Validate server text field is not empty
    if (!serverTextField.text || serverTextField.text.length < 1) {
        [self alertWithTitle:NSLocalizedString(@"Server must not be empty", @"Seafile")];
        return;
    }
    // Validate the URL to ensure it has the correct protocol prefix
    if (![url hasPrefix:HTTP] && ![url hasPrefix:HTTPS]) {
        [self alertWithTitle:NSLocalizedString(@"Invalid Server", @"Seafile")];
        return;
    }
    // Trim trailing slash for uniformity
    if ([url hasSuffix:@"/"])
        url = [url substringToIndex:url.length-1];
    // Initialize or reuse existing connection object
    if (!self.connection)
        connection = [[SeafConnection alloc] initWithUrl:url cacheProvider:SeafGlobal.sharedObject.cacheProvider];
    if (![url isEqualToString:connection.address]) {
        connection.address = url;
    }
    connection.loginDelegate = self;
    connection.delegate = (SeafAppDelegate *)[[UIApplication sharedApplication] delegate];
    SeafShibbolethViewController *c = [[SeafShibbolethViewController alloc] init:connection];
    [self.navigationController pushViewController:c animated:true];
}

- (NSString *)accountServerURL
{
    NSString *address = [self.serverTextField.text stringByTrimmingCharactersInSet:
                         NSCharacterSet.whitespaceAndNewlineCharacterSet];
    if (address.length == 0) return nil;
    if (![address containsString:@"://"]) {
        address = [(self.type == ACCOUNT_OTHER ? HTTPS : self.prefixLabel.text) stringByAppendingString:address];
    }

    NSURLComponents *parts = [NSURLComponents componentsWithString:address];
    NSString *scheme = parts.scheme.lowercaseString;
    if (!([scheme isEqualToString:@"https"] || [scheme isEqualToString:@"http"]) ||
        parts.host.length == 0 || parts.user || parts.password || parts.query || parts.fragment) {
        return nil;
    }
    parts.scheme = scheme;
    NSString *result = parts.URL.absoluteString;
    while ([result hasSuffix:@"/"]) result = [result substringToIndex:result.length - 1];
    return result;
}

- (IBAction)login:(id)sender
{
    // Distinguish between Shibboleth and standard login processes
    if (self.type == ACCOUNT_SHIBBOLETH) {
        return [self shibboleth:sender];
    }
    [usernameTextField resignFirstResponder];
    [serverTextField resignFirstResponder];
    [passwordTextField resignFirstResponder];
    NSString *username = usernameTextField.text;
    NSString *password = passwordTextField.text;

    // Check for non-empty server field
    if (!serverTextField.text || serverTextField.text.length < 1) {
        [self alertWithTitle:NSLocalizedString(@"Server must not be empty", @"Seafile")];
        return;
    }

    NSString *url = [self accountServerURL];
    if (!url) {
        [self alertWithTitle:NSLocalizedString(@"Invalid Server", @"Seafile")];
        return;
    }
    if (!username || username.length < 1) {
        [self alertWithTitle:NSLocalizedString(@"Username must not be empty", @"Seafile")];
        return;
    }
    if (!password || password.length < 1) {
        [self alertWithTitle:NSLocalizedString(@"Password required", @"Seafile")];
        return;
    }
    if (self.serverType && self.serverType.selectedSegmentIndex == 0) {
        if ([username containsString:@":"]) {
            [self alertWithTitle:NSLocalizedString(@"Tên đăng nhập không được chứa dấu hai chấm.", nil)];
            return;
        }
        TranferItLibraryViewController *library = [[TranferItLibraryViewController alloc]
            initWithServer:[NSURL URLWithString:url] username:username password:password];
        [self.navigationController pushViewController:library animated:YES];
        return;
    }
    // Check if this is editing an existing account and account information hasn't changed
    if (self.connection && self.connection.originalUsername && self.connection.originalAddress) {
        if ([self.connection.originalUsername isEqualToString:username] && 
            [self.connection.originalAddress isEqualToString:url]) {
            Debug(@"Account information unchanged, returning directly");
            [self dismissViewControllerAnimated:YES completion:nil];
            return;
        }
        
        // Account information has changed, check if it conflicts with an existing account
        SeafConnection *existingConn = [SeafGlobal.sharedObject getConnection:url username:username];
        if (existingConn) {
            Debug(@"Edited account already exists, switching to that account and deleting the original");
            
            // Delete the original account
            SeafConnection *oldConn = [SeafGlobal.sharedObject getConnection:self.connection.originalAddress 
                                                                     username:self.connection.originalUsername];
            if (oldConn) {
                [oldConn clearAccount];
                [SeafGlobal.sharedObject removeConnection:oldConn];
            }
            
            // Close current view and return to account list
            [self dismissViewControllerAnimated:YES completion:^{
                // Switch account list to the existing account
                [self.startController checkSelectAccount:existingConn];
            }];
            return;
        }
    }
    
    // Setup or reset connection object based on the URL
    if (!self.connection)
        connection = [[SeafConnection alloc] initWithUrl:url cacheProvider:SeafGlobal.sharedObject.cacheProvider];
    if (![url isEqualToString:connection.address]) {
        connection.address = url;
    }
    connection.loginDelegate = self;
    connection.delegate = (SeafAppDelegate *)[[UIApplication sharedApplication] delegate];
    
    [connection loginWithUsername:username password:password];
    [SVProgressHUD showWithStatus:NSLocalizedString(@"Connecting to server", @"Seafile")];
}

- (CGSize)getSizeForText:(NSString *)text maxWidth:(CGFloat)width font:(UIFont*)font  {
    CGSize constraintSize;
    constraintSize.height = MAXFLOAT;
    constraintSize.width = width;
    NSDictionary *attributesDictionary = [NSDictionary dictionaryWithObjectsAndKeys:
                                          font, NSFontAttributeName,
                                          nil];

    CGRect frame = [text boundingRectWithSize:constraintSize
                                      options:NSStringDrawingUsesLineFragmentOrigin
                                   attributes:attributesDictionary
                                      context:nil];

    CGSize stringSize = frame.size;
    return stringSize;
}

// The nib positions the form container against the view's edges with only
// inequality constraints, so its width was ambiguous and on iPhone Duo's outer
// display the switch and clear buttons ran under the camera/status column.
// Replace those with an unambiguous layout centred in the safe area: 30pt
// inset on each side (iPhone), or the nib's fixed width when it has one (iPad).
- (void)pinFormToHorizontalSafeArea
{
    UIView *root = self.view;
    UIView *form = self.serverTextField.superview;
    if (!form || form.superview != root) return;

    for (NSLayoutConstraint *c in [root.constraints copy]) {
        BOOL involvesForm = (c.firstItem == form || c.secondItem == form);
        NSLayoutAttribute attr = c.firstAttribute;
        BOOL horizontal = (attr == NSLayoutAttributeLeading || attr == NSLayoutAttributeTrailing ||
                           attr == NSLayoutAttributeLeft || attr == NSLayoutAttributeRight ||
                           attr == NSLayoutAttributeCenterX);
        if (involvesForm && horizontal) {
            c.active = NO;
        }
    }

    UILayoutGuide *safeArea = root.safeAreaLayoutGuide;
    NSLayoutConstraint *fill = [form.leadingAnchor constraintEqualToAnchor:safeArea.leadingAnchor constant:30];
    fill.priority = UILayoutPriorityDefaultHigh;
    [NSLayoutConstraint activateConstraints:@[
        [form.centerXAnchor constraintEqualToAnchor:safeArea.centerXAnchor],
        [form.leadingAnchor constraintGreaterThanOrEqualToAnchor:safeArea.leadingAnchor constant:16],
        fill,
    ]];
}

- (UITextField *)loginField:(NSString *)label
{
    UITextField *field = [[UITextField alloc] init];
    field.placeholder = label;
    field.accessibilityLabel = label;
    field.font = [UIFont preferredFontForTextStyle:UIFontTextStyleBody];
    field.adjustsFontForContentSizeCategory = YES;
    field.borderStyle = UITextBorderStyleRoundedRect;
    field.autocapitalizationType = UITextAutocapitalizationTypeNone;
    field.autocorrectionType = UITextAutocorrectionTypeNo;
    field.delegate = self;
    [field.heightAnchor constraintGreaterThanOrEqualToConstant:48].active = YES;
    return field;
}

- (void)loadView
{
    if (self.type != ACCOUNT_OTHER) {
        [super loadView];
        return;
    }

    UIView *page = [[UIView alloc] init];
    page.backgroundColor = UIColor.systemBackgroundColor;
    self.view = page;

    self.serverTextField = [self loginField:NSLocalizedString(@"Server address", @"Seafile")];
    self.serverTextField.keyboardType = UIKeyboardTypeURL;
    self.serverTextField.textContentType = UITextContentTypeURL;
    self.serverTextField.returnKeyType = UIReturnKeyNext;
    self.serverTextField.accessibilityIdentifier = @"serverAddress";
    self.usernameTextField = [self loginField:NSLocalizedString(@"Email or Username", @"Seafile")];
    self.usernameTextField.textContentType = UITextContentTypeUsername;
    self.usernameTextField.returnKeyType = UIReturnKeyNext;
    self.passwordTextField = [self loginField:NSLocalizedString(@"Password", @"Seafile")];
    self.passwordTextField.textContentType = UITextContentTypePassword;
    self.passwordTextField.secureTextEntry = YES;
    self.passwordTextField.returnKeyType = UIReturnKeyGo;

    UIButtonConfiguration *style = [UIButtonConfiguration filledButtonConfiguration];
    style.title = NSLocalizedString(@"Login", @"Seafile");
    self.loginButton = [UIButton buttonWithConfiguration:style primaryAction:nil];
    [self.loginButton addTarget:self action:@selector(login:) forControlEvents:UIControlEventTouchUpInside];
    [self.loginButton.heightAnchor constraintGreaterThanOrEqualToConstant:48].active = YES;

    UIStackView *form = [[UIStackView alloc] initWithArrangedSubviews:
                        @[self.serverTextField, self.usernameTextField, self.passwordTextField, self.loginButton]];
    if (!self.connection) {
        self.serverType = [[UISegmentedControl alloc] initWithItems:@[@"TranferIt", @"Seafile"]];
        self.serverType.selectedSegmentIndex = 0;
        self.serverType.accessibilityLabel = NSLocalizedString(@"Loại máy chủ", nil);
        [self.serverType addTarget:self action:@selector(changeServerType) forControlEvents:UIControlEventValueChanged];
        [form insertArrangedSubview:self.serverType atIndex:0];
    }
    form.axis = UILayoutConstraintAxisVertical;
    form.spacing = 14;
    form.translatesAutoresizingMaskIntoConstraints = NO;
    UIScrollView *scroll = [[UIScrollView alloc] init];
    scroll.keyboardDismissMode = UIScrollViewKeyboardDismissModeInteractive;
    scroll.translatesAutoresizingMaskIntoConstraints = NO;
    [page addSubview:scroll];
    [scroll addSubview:form];

    UILayoutGuide *safe = page.safeAreaLayoutGuide;
    NSLayoutConstraint *fill = [form.widthAnchor constraintEqualToAnchor:scroll.frameLayoutGuide.widthAnchor constant:-48];
    fill.priority = UILayoutPriorityDefaultHigh;
    [NSLayoutConstraint activateConstraints:@[
        [scroll.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor],
        [scroll.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor],
        [scroll.topAnchor constraintEqualToAnchor:safe.topAnchor],
        [scroll.bottomAnchor constraintEqualToAnchor:page.keyboardLayoutGuide.topAnchor],
        [scroll.contentLayoutGuide.widthAnchor constraintEqualToAnchor:scroll.frameLayoutGuide.widthAnchor],
        [form.centerXAnchor constraintEqualToAnchor:scroll.contentLayoutGuide.centerXAnchor],
        [form.topAnchor constraintEqualToAnchor:scroll.contentLayoutGuide.topAnchor constant:26],
        [form.bottomAnchor constraintEqualToAnchor:scroll.contentLayoutGuide.bottomAnchor constant:-26],
        [form.widthAnchor constraintLessThanOrEqualToConstant:460],
        [form.widthAnchor constraintLessThanOrEqualToAnchor:scroll.frameLayoutGuide.widthAnchor constant:-48],
        fill,
    ]];
}

- (void)changeServerType
{
    BOOL tranferIt = self.serverType.selectedSegmentIndex == 0;
    NSUserDefaults *settings = NSUserDefaults.standardUserDefaults;
    self.serverTextField.placeholder = tranferIt ? @"http://192.168.1.10:8080" : @"https://seafile.example.com";
    self.serverTextField.text = tranferIt ? [settings stringForKey:@"TranferItServer"] : nil;
    self.usernameTextField.text = tranferIt ? [settings stringForKey:@"TranferItUsername"] : nil;
    self.passwordTextField.text = nil;
}

- (void)viewDidLoad
{
    [super viewDidLoad];
    if (self.type == ACCOUNT_OTHER) {
        self.title = NSLocalizedString(@"Add Server", @"Seafile");
        self.navigationItem.leftBarButtonItem = [[UIBarButtonItem alloc]
            initWithBarButtonSystemItem:UIBarButtonSystemItemCancel target:self action:@selector(cancel:)];
        self.serverTextField.text = self.connection.address;
        self.usernameTextField.text = self.connection.username;
        if (self.serverType) [self changeServerType];
        [SeafNavigationBarStyler applyStandardAppearanceToNavigationController:self.navigationController];
        return;
    }

    // Do any additional setup after loading the view from its nib.
    self.edgesForExtendedLayout = UIRectEdgeNone;
    // Setup flexible margins for subviews for proper resizing behavior.
    for (UIView *v in self.view.subviews) {
        v.autoresizingMask = UIViewAutoresizingFlexibleLeftMargin| UIViewAutoresizingFlexibleRightMargin
        | UIViewAutoresizingFlexibleTopMargin | UIViewAutoresizingFlexibleBottomMargin;
    }
    [self pinFormToHorizontalSafeArea];
    UIBarButtonItem *cancelItem = [[UIBarButtonItem alloc] initWithBarButtonSystemItem:UIBarButtonSystemItemCancel target:self action:@selector(cancel:)];
    self.navigationItem.leftBarButtonItem = cancelItem;

    loginButton.layer.borderColor = [[SeafTheme primarySurface] CGColor];
    loginButton.layer.borderWidth = 0.0f;
    loginButton.layer.cornerRadius = 4.0f;
    [loginButton setTitle:NSLocalizedString(@"Login", @"Seafile") forState:UIControlStateNormal];
    [loginButton setTitle:NSLocalizedString(@"Login", @"Seafile") forState:UIControlStateHighlighted];
    [self.privacyPolicyButton setTitle:NSLocalizedString(@"Privacy Policy", @"Seafile") forState:UIControlStateNormal];

    _httpsLabel.text = @"https";
    serverTextField.clearButtonMode = UITextFieldViewModeNever;
    serverTextField.placeholder = NSLocalizedString(@"Server, like https://seafile.cc", @"Seafile");
    
    // Adjust the UI based on account type.
    if (self.type != ACCOUNT_SHIBBOLETH) {
        self.title = [APP_NAME stringByAppendingFormat:@" %@", NSLocalizedString(@"Account", @"Seafile")];
        usernameTextField.placeholder = NSLocalizedString(@"Email or Username", @"Seafile");
        passwordTextField.placeholder = NSLocalizedString(@"Password", @"Seafile");
    } else {
        self.title = NSLocalizedString(@"Single Sign On", @"Seafile");
        self.loginBtnTopConstraint.constant = 44;
        [usernameTextField removeFromSuperview];
        [passwordTextField removeFromSuperview];
    }
    
    // Configure the switch for HTTPS and set the initial server URL if needed.
    BOOL https = true;
    _httpsSwitch.on = true;
    switch (self.type) {
        case ACCOUNT_SEACLOUD:
            serverTextField.enabled = false;
            _httpsSwitch.enabled = false;
            serverTextField.text = SERVER_SEACLOUD;
            break;
        case ACCOUNT_OTHER:{
#if DEBUG
            serverTextField.text = @"dev.seafile.com/seahub";
            usernameTextField.text = @"demo@seafile.com";
            passwordTextField.text = @"";
#else

#endif
        }
            break;
        case ACCOUNT_SHIBBOLETH:
            _httpsSwitch.enabled = false;
#if DEBUG
            serverTextField.text = @"dev.seafile.com/seahub/";
//            serverTextField.text = @"dev2.seafile.com/seahub/";
#else

#endif
            break;
        default:
            break;
    }
    
    // Modify this part of the code to allow editing all fields in edit mode
    if (self.connection) {
        https = [connection.address hasPrefix:HTTPS];
        _httpsSwitch.on = https;
        [self httpsSwitchFlip:_httpsSwitch];
        serverTextField.text = [connection.address componentsSeparatedByString:@"//"].lastObject;
        usernameTextField.text = connection.username;
        passwordTextField.text = nil;
        
        // Keep these fields editable in edit mode
        // But for seacloud.cc accounts, still disable the server field and HTTPS switch
        if (self.type == ACCOUNT_SEACLOUD) {
            serverTextField.enabled = false;
            _httpsSwitch.enabled = false;
        } else {
            serverTextField.enabled = true;
            usernameTextField.enabled = true;
            _httpsSwitch.enabled = true;
        }
        
        // Ensure the HTTPS switch remains disabled for Shibboleth type
        if (self.type == ACCOUNT_SHIBBOLETH) {
            _httpsSwitch.enabled = false;
        }
    }
    [self.serverTextField setDelegate:self];
    
    // Setup navigation bar appearance for iOS 15 and later.
    [SeafNavigationBarStyler applyStandardAppearanceToNavigationController:self.navigationController];
    self.navigationController.navigationBar.tintColor = BAR_COLOR;
}

- (void)didReceiveMemoryWarning
{
    [super didReceiveMemoryWarning];
    // Dispose of any resources that can be recreated.
}


- (void)viewDidUnload
{
    [self setServerTextField:nil];
    [self setUsernameTextField:nil];
    [self setPasswordTextField:nil];
    [self setLoginButton:nil];
    [super viewDidUnload];
}

#pragma mark - SeafLoginDelegate
// Handle client certificate selection needed for certain secure connections.
- (NSData *)getClientCertPersistentRef:(NSURLCredential *__autoreleasing *)credential
{
    __block NSURLCredential *b_cred = NULL;
    __block NSData *b_key;
    dispatch_semaphore_t semaphore = dispatch_semaphore_create(0);
    BOOL ret = [self getClientCert:^(NSData *key, NSURLCredential *cred) {
        b_cred = cred;
        b_key = key;
        dispatch_semaphore_signal(semaphore);

    }];
    if (!ret) return nil;

    dispatch_semaphore_wait(semaphore, DISPATCH_TIME_FOREVER);
    Debug("Choosed credential: %@", b_cred);
    *credential = b_cred;
    return b_key;
}

// Initiate client certificate retrieval from keychain.
- (BOOL)getClientCert:(void (^)(NSData *key, NSURLCredential *cred))completeHandler
{
    NSDictionary *dict = [SeafStorage.sharedObject getAllSecIdentities];
    if (dict.count == 0) {
        Warning("No client certificates.");
        dispatch_async(dispatch_get_main_queue(), ^{
            [SVProgressHUD showErrorWithStatus:NSLocalizedString(@"No available certificates", @"Seafile")];
        });
        return false;
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        [SeafStorage.sharedObject chooseCertFrom:dict handler:^(CFDataRef persistentRef, SecIdentityRef identity) {
            if (!identity || ! persistentRef) completeHandler(nil, nil);
            completeHandler((__bridge NSData *)persistentRef, [SecurityUtilities getCredentialFromSecIdentity:identity]);
        } from:self];
    });
    return true;
}

// Dialog for invalid SSL certificates.
- (void)authorizeInvalidCert:(NSURLProtectionSpace *)protectionSpace yes:(void (^)(void))yes no:(void (^)(void))no
{
    NSString *title = [NSString stringWithFormat:NSLocalizedString(@"%@ can't verify the identity of the website \"%@\"", @"Seafile"), APP_NAME, protectionSpace.host];
    NSString *message = NSLocalizedString(@"The certificate from this website is invalid. Would you like to connect to the server anyway?", @"Seafile");
    [self alertWithTitle:title message:message yes:yes no:no];
}

// Simplified version for synchronous handling of invalid SSL certificate acceptance.
- (BOOL)authorizeInvalidCert:(NSURLProtectionSpace *)protectionSpace
{
    __block BOOL ret = false;
    dispatch_semaphore_t semaphore = dispatch_semaphore_create(0);
    dispatch_block_t block = ^{
        [self authorizeInvalidCert:protectionSpace yes:^{
            ret = true;
            dispatch_semaphore_signal(semaphore);
        } no:^{
            ret = false;
            dispatch_semaphore_signal(semaphore);
        }];
    };
    block();
    dispatch_semaphore_wait(semaphore, DISPATCH_TIME_FOREVER);
    return ret;
}

- (void)loginSuccess:(SeafConnection *)conn
{
    if (conn != connection)
        return;

    Debug("login success");
    
    // Resume tasks for this account's queue
    SeafAccountTaskQueue *accountQueue = [[SeafDataTaskManager sharedObject] accountQueueForConnection:conn];
    [accountQueue resumeAllTasks];

    [conn getServerInfo:^(bool result) {
        Debug("Get server info result: %d", result);
        [SVProgressHUD dismiss];
        connection.loginDelegate = nil;        
        
        BOOL ret = [startController saveAccount:connection];
        if (ret) {
            [self.navigationController dismissViewControllerAnimated:YES completion:nil];
            [startController checkSelectAccount:connection];
            [startController refreshAccountInfo:connection];
        } else {
            Warning("Failed to save account.");
            [self alertWithTitle:NSLocalizedString(@"Failed to save account", @"Seafile")];
        }
    }];
}

- (void)twoStepVerification
{
    [self popupTwoStepVerificationViewHandler:^(NSString *input, BOOL remember) {
        if (!input || input.length == 0) {
            [self alertWithTitle:NSLocalizedString(@"Verification code must not be empty", @"Seafile")];
            return;
        }
        
        NSString *username = usernameTextField.text;
        NSString *password = passwordTextField.text;
        [connection loginWithUsername:username password:password otp:input rememberDevice:remember];
        [SVProgressHUD showWithStatus:NSLocalizedString(@"Connecting to server", @"Seafile")];
    }];
}

- (void)loginFailed:(SeafConnection *)conn response:(NSHTTPURLResponse *)response error:(NSError *)error
{
    Debug("Failed to login: %@ %@\n", conn.address, error);
    if (conn != connection)
        return;

    if (error.code == kCFURLErrorCancelled) {
        return;
    }
    
    long errorCode = response.statusCode;
    if (errorCode == HTTP_ERR_LOGIN_INCORRECT_PASSWORD) {
        [SVProgressHUD dismiss];
        NSString * otp = [response.allHeaderFields objectForKey:@"X-Seafile-OTP"];
        if ([@"required" isEqualToString:otp]) {
            [self twoStepVerification];
        } else
            [self alertWithTitle:NSLocalizedString(@"Wrong username or password", @"Seafile")];
    } else {
        NSString *msg = NSLocalizedString(@"Failed to login", @"Seafile");
        [SVProgressHUD showErrorWithStatus:[msg stringByAppendingFormat:@": %@", error.localizedDescription]];
    }
}

- (BOOL)textFieldShouldReturn:(UITextField *)textField
{
    if (textField == self.serverTextField) {
        [self.usernameTextField becomeFirstResponder];
    } else if (textField == self.usernameTextField) {
        [self.passwordTextField becomeFirstResponder];
    } else {
        [self.passwordTextField resignFirstResponder];
        [self login:nil];
    }
    return YES;
}

- (BOOL)textField:(UITextField *)textField shouldChangeCharactersInRange:(NSRange)range replacementString:(NSString *)string
{
    return YES;
}

- (IBAction)readPrivacyPolocy:(id)sender {
    SeafPrivacyPolicyViewController *vc = [[SeafPrivacyPolicyViewController alloc] init];
    if (IsIpad()) {
        UINavigationController *nc = [[UINavigationController alloc] initWithRootViewController:vc];
        [nc setModalPresentationStyle:UIModalPresentationFullScreen];
        nc.navigationBar.tintColor = BAR_COLOR;
        [self presentViewController:nc animated:true completion:nil];
    } else {
        vc.hidesBottomBarWhenPushed = true;
        [self.navigationController pushViewController:vc animated:true];
    }
}

- (void)clearEditedAccount {
    // Check if this is account editing mode (has original account information)
    if (connection.originalUsername != nil && connection.originalAddress != nil) {
        // Delete the original account before editing
        SeafConnection *oldConn = [SeafGlobal.sharedObject getConnection:connection.originalAddress username:connection.originalUsername];
        if (oldConn) {
            [oldConn logoutAndAccountClear];
            [SeafGlobal.sharedObject removeConnection:oldConn];
        }
        
        // Clear temporarily saved original account information
        connection.originalUsername = nil;
        connection.originalAddress = nil;
    }
}
@end

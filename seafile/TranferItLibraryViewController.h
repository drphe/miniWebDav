#import <UIKit/UIKit.h>

NS_ASSUME_NONNULL_BEGIN

@interface TranferItLibraryViewController : UITableViewController
- (instancetype)initWithServer:(NSURL *)server
                      username:(NSString *)username
                      password:(NSString *)password;
@end

NS_ASSUME_NONNULL_END

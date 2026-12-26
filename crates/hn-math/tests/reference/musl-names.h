// Put before every musl file, so that nothing meets macOS's functions of the same name.
// The system's own header goes first and keeps its names.
#include <math.h>
#define hidden
#define weak_alias(old, new)
#define acosf m_acosf
#define asinf m_asinf
#define atan2f m_atan2f
#define atanf m_atanf
#define ceilf m_ceilf
#define cosf m_cosf
#define expf m_expf
#define floor m_floor
#define floorf m_floorf
#define fmod m_fmod
#define fmodf m_fmodf
#define ldexp m_ldexp
#define scalbn m_scalbn
#define log m_log
#define log10f m_log10f
#define logf m_logf
#define pow m_pow
#define powf m_powf
#define sin m_sin
#define sinf m_sinf
#define sqrt m_sqrt
#define sqrtf m_sqrtf
#define tanf m_tanf
// macOS's header has these for its own names only.
double sqrt(double);
double floor(double);
double scalbn(double, int);
double ldexp(double, int);
float sqrtf(float);
float atanf(float);

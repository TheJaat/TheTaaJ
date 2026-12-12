/* liblatetls - a library with a thread-local, which dlopen refuses for
 * now (shlib-8): a late library's thread-locals come with shlib-9's
 * static reserve. */

__thread int late_tls = 5;

int late_tls_get(void)
{
    return late_tls;
}

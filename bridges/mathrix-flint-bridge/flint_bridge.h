#ifndef MATHRIX_FLINT_BRIDGE_H
#define MATHRIX_FLINT_BRIDGE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#if defined(_WIN32) || defined(__CYGWIN__)
#  if defined(MATHRIX_FLINT_BRIDGE_BUILD)
#    define MATHRIX_FLINT_API __declspec(dllexport)
#  else
#    define MATHRIX_FLINT_API __declspec(dllimport)
#  endif
#else
#  define MATHRIX_FLINT_API __attribute__((visibility("default")))
#endif

/** Stable C11 ABI version validated by `mathrix-eval::FlintBackend::probe()`. */
#define MATHRIX_FLINT_BRIDGE_ABI_VERSION 1u

/** Return codes for every bridge call. */
enum MathrixFlintStatus {
    MATHRIX_FLINT_OK = 0,
    MATHRIX_FLINT_ERR_NULL_ARG = -1,
    MATHRIX_FLINT_ERR_BUFFER_TOO_SMALL = -2,
    MATHRIX_FLINT_ERR_PARSE = -3,
    MATHRIX_FLINT_ERR_DOMAIN = -4,
    MATHRIX_FLINT_ERR_UNSUPPORTED = -5,
    MATHRIX_FLINT_ERR_INTERNAL = -6
};

/** Returns MATHRIX_FLINT_BRIDGE_ABI_VERSION (1). */
MATHRIX_FLINT_API uint32_t mathrix_flint_abi_version(void);

/** Writes the linked FLINT version string (e.g., "3.1.2") into `buf`. */
MATHRIX_FLINT_API int32_t mathrix_flint_version_string(char *buf, size_t cap);

/**
 * Evaluates pi to `prec_bits` bits using FLINT Arb (`arb_const_pi`),
 * writing decimal midpoint into `out_mid` and radius bound into `out_rad`.
 */
MATHRIX_FLINT_API int32_t mathrix_flint_arb_pi(
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap);

/** Evaluates sin(x) using FLINT Arb (`arb_sin`) from a decimal string `x_dec`. */
MATHRIX_FLINT_API int32_t mathrix_flint_arb_sin(
    const char *x_dec,
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap);

/** Evaluates cos(x) using FLINT Arb (`arb_cos`) from a decimal string `x_dec`. */
MATHRIX_FLINT_API int32_t mathrix_flint_arb_cos(
    const char *x_dec,
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap);

/** Evaluates exp(x) using FLINT Arb (`arb_exp`) from a decimal string `x_dec`. */
MATHRIX_FLINT_API int32_t mathrix_flint_arb_exp(
    const char *x_dec,
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap);

/**
 * Computes the exact minimal polynomial of a `qqbar` algebraic expression
 * (specified as integer polynomial coefficients `"c0,c1,...,cd"` and root index)
 * or simple algebraic constant, writing canonical coefficients to `out_poly`.
 */
MATHRIX_FLINT_API int32_t mathrix_flint_qqbar_minpoly(
    const char *expr_utf8,
    char *out_poly,
    size_t cap);

/**
 * Factors a multivariate integer polynomial over Z using `fmpz_mpoly_factor`.
 * `vars_csv` lists comma-separated variable names (e.g., `"x,y"`).
 * Writes canonical factorized MathRix syntax into `out_factors`.
 */
MATHRIX_FLINT_API int32_t mathrix_flint_fmpz_mpoly_factor(
    const char *poly_utf8,
    const char *vars_csv,
    char *out_factors,
    size_t cap);

#ifdef __cplusplus
}
#endif

#endif /* MATHRIX_FLINT_BRIDGE_H */

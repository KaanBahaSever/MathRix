#define MATHRIX_FLINT_BRIDGE_BUILD 1
#include "flint_bridge.h"

#include <flint/arb.h>
#include <flint/arf.h>
#include <flint/flint.h>
#include <flint/fmpz.h>
#include <flint/fmpz_mpoly_factor.h>
#include <flint/fmpz_poly.h>
#include <flint/mag.h>
#include <flint/qqbar.h>

#include <ctype.h>
#include <errno.h>
#include <limits.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int32_t copy_cstr(const char *src, char *dst, size_t cap) {
    if (!src || !dst || cap == 0) {
        return MATHRIX_FLINT_ERR_NULL_ARG;
    }
    size_t n = strlen(src);
    if (n + 1 > cap) {
        return MATHRIX_FLINT_ERR_BUFFER_TOO_SMALL;
    }
    memcpy(dst, src, n + 1);
    return MATHRIX_FLINT_OK;
}

static int32_t format_arb_ball(
    const arb_t val,
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap) {
    if (!out_mid || !out_rad || mid_cap == 0 || rad_cap == 0) {
        return MATHRIX_FLINT_ERR_NULL_ARG;
    }
    slong digits = (slong)((double)prec_bits * 0.3010299956639812) + 4;
    if (digits < 12) {
        digits = 12;
    }

    char *mid_s = arb_get_str(val, digits, ARB_STR_NO_RADIUS);
    if (!mid_s) {
        return MATHRIX_FLINT_ERR_INTERNAL;
    }
    int32_t rc_mid = copy_cstr(mid_s, out_mid, mid_cap);
    flint_free(mid_s);
    if (rc_mid != MATHRIX_FLINT_OK) {
        return rc_mid;
    }

    double rad_d = mag_get_d(arb_radref(val));
    int written = snprintf(out_rad, rad_cap, "%.6e", rad_d);
    if (written < 0 || (size_t)written >= rad_cap) {
        return MATHRIX_FLINT_ERR_BUFFER_TOO_SMALL;
    }
    return MATHRIX_FLINT_OK;
}

static uint32_t clamp_prec(uint32_t prec_bits) {
    if (prec_bits < 64u) {
        return 64u;
    }
    if (prec_bits > 65536u) {
        return 65536u;
    }
    return prec_bits;
}

uint32_t mathrix_flint_abi_version(void) {
    return MATHRIX_FLINT_BRIDGE_ABI_VERSION;
}

int32_t mathrix_flint_version_string(char *buf, size_t cap) {
    return copy_cstr(flint_version, buf, cap);
}

int32_t mathrix_flint_arb_pi(
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap) {
    uint32_t p = clamp_prec(prec_bits);
    arb_t pi_val;
    arb_init(pi_val);
    arb_const_pi(pi_val, (slong)p);
    int32_t rc = format_arb_ball(pi_val, p, out_mid, mid_cap, out_rad, rad_cap);
    arb_clear(pi_val);
    return rc;
}

static int32_t eval_arb_unary(
    const char *x_dec,
    uint32_t prec_bits,
    void (*fn)(arb_t, const arb_t, slong),
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap) {
    if (!x_dec || !out_mid || !out_rad) {
        return MATHRIX_FLINT_ERR_NULL_ARG;
    }
    uint32_t p = clamp_prec(prec_bits);
    arb_t x, y;
    arb_init(x);
    arb_init(y);

    if (arb_set_str(x, x_dec, (slong)p) != 0) {
        arb_clear(x);
        arb_clear(y);
        return MATHRIX_FLINT_ERR_PARSE;
    }
    fn(y, x, (slong)p);
    int32_t rc = format_arb_ball(y, p, out_mid, mid_cap, out_rad, rad_cap);

    arb_clear(x);
    arb_clear(y);
    return rc;
}

int32_t mathrix_flint_arb_sin(
    const char *x_dec,
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap) {
    return eval_arb_unary(x_dec, prec_bits, arb_sin, out_mid, mid_cap, out_rad, rad_cap);
}

int32_t mathrix_flint_arb_cos(
    const char *x_dec,
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap) {
    return eval_arb_unary(x_dec, prec_bits, arb_cos, out_mid, mid_cap, out_rad, rad_cap);
}

int32_t mathrix_flint_arb_exp(
    const char *x_dec,
    uint32_t prec_bits,
    char *out_mid,
    size_t mid_cap,
    char *out_rad,
    size_t rad_cap) {
    return eval_arb_unary(x_dec, prec_bits, arb_exp, out_mid, mid_cap, out_rad, rad_cap);
}

static int parse_strict_i64(const char *s, const char **end_out, long long *val_out) {
    while (*s == ' ' || *s == '\t') {
        s++;
    }
    if (*s == '\0') {
        return 0;
    }
    errno = 0;
    char *endptr = NULL;
    long long v = strtoll(s, &endptr, 10);
    if (errno == ERANGE || endptr == s) {
        return 0;
    }
    while (*endptr == ' ' || *endptr == '\t') {
        endptr++;
    }
    *end_out = endptr;
    *val_out = v;
    return 1;
}

int32_t mathrix_flint_qqbar_minpoly(
    const char *expr_utf8,
    char *out_poly,
    size_t cap) {
    if (!expr_utf8 || !out_poly || cap == 0) {
        return MATHRIX_FLINT_ERR_NULL_ARG;
    }
    /* Accepts exact algebraic sqrt(n) for integer n or exact integer n (strict parsing). */
    const char *p = expr_utf8;
    while (*p == ' ' || *p == '\t') {
        p++;
    }
    qqbar_t alpha;
    qqbar_init(alpha);

    if (strncmp(p, "sqrt(", 5) == 0) {
        const char *after = NULL;
        long long n = 0;
        if (!parse_strict_i64(p + 5, &after, &n) || *after != ')') {
            qqbar_clear(alpha);
            return MATHRIX_FLINT_ERR_PARSE;
        }
        after++;
        while (*after == ' ' || *after == '\t') {
            after++;
        }
        if (*after != '\0') {
            qqbar_clear(alpha);
            return MATHRIX_FLINT_ERR_PARSE;
        }
        qqbar_set_si(alpha, (slong)n);
        qqbar_sqrt(alpha, alpha);
    } else {
        const char *after = NULL;
        long long n = 0;
        if (!parse_strict_i64(p, &after, &n) || *after != '\0') {
            qqbar_clear(alpha);
            return MATHRIX_FLINT_ERR_PARSE;
        }
        qqbar_set_si(alpha, (slong)n);
    }

    const fmpz_poly_struct *poly = QQBAR_POLY(alpha);
    char *pretty = fmpz_poly_get_str_pretty(poly, "x");
    if (!pretty) {
        qqbar_clear(alpha);
        return MATHRIX_FLINT_ERR_INTERNAL;
    }
    int32_t rc = copy_cstr(pretty, out_poly, cap);
    flint_free(pretty);
    qqbar_clear(alpha);
    return rc;
}

int32_t mathrix_flint_fmpz_mpoly_factor(
    const char *poly_utf8,
    const char *vars_csv,
    char *out_factors,
    size_t cap) {
    if (!poly_utf8 || !vars_csv || !out_factors || cap == 0) {
        return MATHRIX_FLINT_ERR_NULL_ARG;
    }

    char *vars_copy = strdup(vars_csv);
    if (!vars_copy) {
        return MATHRIX_FLINT_ERR_INTERNAL;
    }
    /* Thread-safe manual comma splitter (zero strtok global state). */
    const char *vars[16];
    slong nvars = 0;
    char *cursor = vars_copy;
    while (*cursor != '\0') {
        char *comma = strchr(cursor, ',');
        if (comma) {
            *comma = '\0';
        }
        char *tok = cursor;
        while (*tok == ' ' || *tok == '\t') {
            tok++;
        }
        size_t tlen = strlen(tok);
        while (tlen > 0 && (tok[tlen - 1] == ' ' || tok[tlen - 1] == '\t')) {
            tok[--tlen] = '\0';
        }
        if (tlen > 0) {
            if (nvars >= 16) {
                free(vars_copy);
                return MATHRIX_FLINT_ERR_PARSE;
            }
            vars[nvars++] = tok;
        }
        if (!comma) {
            break;
        }
        cursor = comma + 1;
    }
    if (nvars == 0) {
        free(vars_copy);
        return MATHRIX_FLINT_ERR_PARSE;
    }

    fmpz_mpoly_ctx_t ctx;
    fmpz_mpoly_ctx_init(ctx, nvars, ORD_LEX);
    fmpz_mpoly_t poly;
    fmpz_mpoly_init(poly, ctx);

    if (fmpz_mpoly_set_str_pretty(poly, poly_utf8, vars, ctx) != 0) {
        fmpz_mpoly_clear(poly, ctx);
        fmpz_mpoly_ctx_clear(ctx);
        free(vars_copy);
        return MATHRIX_FLINT_ERR_PARSE;
    }

    fmpz_mpoly_factor_t fac;
    fmpz_mpoly_factor_init(fac, ctx);
    int ok = fmpz_mpoly_factor(fac, poly, ctx);
    if (!ok) {
        if (pos == 0) {
        int32_t rc_one = copy_cstr("1", out_factors, cap);
        fmpz_mpoly_factor_clear(fac, ctx);
        fmpz_mpoly_clear(poly, ctx);
        fmpz_mpoly_ctx_clear(ctx);
        free(vars_copy);
        return rc_one;
    }

    fmpz_mpoly_factor_clear(fac, ctx);
        fmpz_mpoly_clear(poly, ctx);
        fmpz_mpoly_ctx_clear(ctx);
        free(vars_copy);
        return MATHRIX_FLINT_ERR_INTERNAL;
    }

    size_t pos = 0;
    out_factors[0] = '\0';
    fmpz_t content;
    fmpz_init(content);
    fmpz_mpoly_factor_get_constant_fmpz(content, fac, ctx);
    if (!fmpz_is_one(content)) {
        char *c_str = fmpz_get_str(NULL, 10, content);
        if (c_str) {
            int w = snprintf(out_factors + pos, cap - pos, "%s", c_str);
            flint_free(c_str);
            if (w < 0 || (size_t)w >= cap - pos) {
                fmpz_clear(content);
                if (pos == 0) {
        int32_t rc_one = copy_cstr("1", out_factors, cap);
        fmpz_mpoly_factor_clear(fac, ctx);
        fmpz_mpoly_clear(poly, ctx);
        fmpz_mpoly_ctx_clear(ctx);
        free(vars_copy);
        return rc_one;
    }

    fmpz_mpoly_factor_clear(fac, ctx);
                fmpz_mpoly_clear(poly, ctx);
                fmpz_mpoly_ctx_clear(ctx);
                free(vars_copy);
                return MATHRIX_FLINT_ERR_BUFFER_TOO_SMALL;
            }
            pos += (size_t)w;
        }
    }
    fmpz_clear(content);

    slong nfac = fmpz_mpoly_factor_length(fac, ctx);
    for (slong i = 0; i < nfac; i++) {
        fmpz_mpoly_t base;
        fmpz_mpoly_init(base, ctx);
        fmpz_mpoly_factor_get_base(base, fac, i, ctx);
        slong exp_ui = (slong)fmpz_mpoly_factor_get_exp_ui(fac, i, ctx);
        char *b_str = fmpz_mpoly_get_str_pretty(base, vars, ctx);
        fmpz_mpoly_clear(base, ctx);
        if (!b_str) {
            continue;
        }
        int w = (exp_ui > 1)
            ? snprintf(out_factors + pos, cap - pos, "%s(%s)^%ld", pos > 0 ? "*" : "", b_str, (long)exp_ui)
            : snprintf(out_factors + pos, cap - pos, "%s(%s)", pos > 0 ? "*" : "", b_str);
        flint_free(b_str);
        if (w < 0 || (size_t)w >= cap - pos) {
            if (pos == 0) {
        int32_t rc_one = copy_cstr("1", out_factors, cap);
        fmpz_mpoly_factor_clear(fac, ctx);
        fmpz_mpoly_clear(poly, ctx);
        fmpz_mpoly_ctx_clear(ctx);
        free(vars_copy);
        return rc_one;
    }

    fmpz_mpoly_factor_clear(fac, ctx);
            fmpz_mpoly_clear(poly, ctx);
            fmpz_mpoly_ctx_clear(ctx);
            free(vars_copy);
            return MATHRIX_FLINT_ERR_BUFFER_TOO_SMALL;
        }
        pos += (size_t)w;
    }

    if (pos == 0) {
        int32_t rc_one = copy_cstr("1", out_factors, cap);
        fmpz_mpoly_factor_clear(fac, ctx);
        fmpz_mpoly_clear(poly, ctx);
        fmpz_mpoly_ctx_clear(ctx);
        free(vars_copy);
        return rc_one;
    }

    fmpz_mpoly_factor_clear(fac, ctx);
    fmpz_mpoly_clear(poly, ctx);
    fmpz_mpoly_ctx_clear(ctx);
    free(vars_copy);
    return MATHRIX_FLINT_OK;
}

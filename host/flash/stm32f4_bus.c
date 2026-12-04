/* SPDX-License-Identifier: Apache-2.0
 *
 * STM32F4 bus routines (dulse-design docs/152 W10): a UART transmit, an I2C master transfer and scan, and a SPI
 * master transfer, each run from SRAM by `dory bus` (host/src/busrun.rs) the way the flash routines are run: r0 a
 * pointer to the job block, SP above the routine, LR at a BKPT, the status in r0 when the core halts there.
 * Built by host/flash/build.sh into parts/flash/stm32f4-bus.elf. Used by parts/stm32f42x.toml and stm32f40x.toml.
 *
 * Each entry has two ways to run, picked by the job's `base`:
 *  - base != 0: the chip's own peripheral at that address (USART, I2C or SPI). dory has already turned its clock
 *    on, put the pins on their AF and written the rate (BRR, CR2 FREQ/CCR/TRISE, CR1 BR) from the clock it read out
 *    of RCC, so this only moves the bytes.
 *  - base == 0: a bit-bang on GPIO pins, timed on the DWT cycle counter (dory turns DWT_CTRL.CYCCNTENA on). The
 *    pins are (port base, bit) pairs; dory has set them up first (outputs push-pull, I2C's open drain with the
 *    pull the user asked for).
 *
 * Registers: RM0090 rev 22 §30.6 (USART_SR TXE bit 7, TC bit 6; DR +0x04), §27.6 (I2C_CR1, SR1, SR2, DR), §28.5
 * (SPI_SR RXNE, TXE, BSY; DR +0x0C), §8.4 (GPIOx_IDR +0x10, BSRR +0x18, ODR +0x14). The I2C sequences follow ST's
 * HAL_I2C_Master_Receive (STM32CubeF4 stm32f4xx_hal_i2c.c): the 1, 2 and 3-or-more byte cases, POS for two bytes.
 *
 * Every wait feeds the IWDG (KR 0xAAAA does nothing when it's off) and gives up after `spin` tries. Interrupts are
 * off (dory sets PRIMASK) while this runs. armv6-m, no globals, no static data, no function pointers: the fake
 * bench (host/src/fake_thumb.rs) runs these same bytes from wherever they're loaded.
 */
#include <stdint.h>

#define R32(a) (*(volatile uint32_t *)(a))
#define IWDG_KR R32(0x40003000u)
#define CYCCNT R32(0xE0001004u)
#define FEED() (IWDG_KR = 0xAAAAu)

/* The job block, words; the host's side is host/src/busrun.rs (Job) */
struct job {
    uint32_t status;  /* out: ST_* */
    uint32_t where;   /* out: which wait ran out (W_*), or the byte a NACK came on */
    uint32_t base;    /* the peripheral, or 0 for the bit-bang */
    uint32_t spin;    /* tries per wait */
    uint32_t n_w;     /* bytes written, from data[0] */
    uint32_t n_r;     /* bytes read, into data[n_w] */
    uint32_t addr;    /* I2C: the 7-bit address */
    uint32_t cycles;  /* bit-bang: a UART bit, or half an I2C/SPI clock, in core cycles */
    uint32_t pin[8];  /* bit-bang: (port base, bit) x 4. UART: TX. I2C: SCL, SDA. SPI: CS, SCK, MOSI, MISO;
                       * the peripheral's SPI uses pin[0..1] for its CS */
    uint32_t acks;    /* out, I2C: bytes ACKed after the address */
    uint32_t took;    /* out: core cycles the call took (CYCCNT) */
    uint32_t spare[2];
    uint8_t data[];   /* the bytes; i2c_scan: 16 bytes, a bit per address 0-127 that ACKed */
};

#define ST_OK 0u
#define ST_TIMEOUT 1u
#define ST_NACK_ADDR 2u
#define ST_NACK_DATA 3u
#define ST_BUSY 4u
#define ST_ARLO 5u
#define ST_BERR 6u

/* where a wait ran out */
#define W_TXE 1u
#define W_TC 2u
#define W_SB 3u
#define W_ADDR 4u
#define W_BTF 5u
#define W_RXNE 6u
#define W_STOP 7u
#define W_BUSY 8u
#define W_SCL 9u
#define W_BSY 10u

/* ------------------------------------------------------------------ GPIO and time for the bit-bang */

#define IDR(p) R32((p) + 0x10u)
#define BSRR(p) R32((p) + 0x18u)

static void pin_hi(const struct job *j, int k)
{
    BSRR(j->pin[2 * k]) = 1u << j->pin[2 * k + 1];
}

static void pin_lo(const struct job *j, int k)
{
    BSRR(j->pin[2 * k]) = 1u << (j->pin[2 * k + 1] + 16u);
}

static uint32_t pin_in(const struct job *j, int k)
{
    return (IDR(j->pin[2 * k]) >> j->pin[2 * k + 1]) & 1u;
}

/* Wait until CYCCNT reaches t (wraps: the difference is signed) */
static void until(uint32_t t)
{
    while ((int32_t)(CYCCNT - t) < 0)
        FEED();
}

/* ------------------------------------------------------------------ UART */

#define USART_SR(b) R32(b)
#define USART_DR(b) R32((b) + 0x04u)
#define SR_TC (1u << 6)
#define SR_TXE (1u << 7)

static uint32_t wait_set(uint32_t reg, uint32_t bits, uint32_t spin)
{
    while (!(R32(reg) & bits)) {
        FEED();
        if (!spin--)
            return 0;
    }
    return 1;
}

/* 8N1, n_w bytes from data. Peripheral: TXE per byte, TC at the end. Bit-bang on pin 0: a start bit, 8 bits LSB
 * first, a stop bit, each `cycles` long from one running deadline so the error doesn't add up. */
static uint32_t do_uart_tx(struct job *j)
{
    uint32_t b = j->base, i;
    if (b) {
        for (i = 0; i < j->n_w; i++) {
            if (!wait_set(b, SR_TXE, j->spin)) {
                j->where = W_TXE;
                return j->status = ST_TIMEOUT;
            }
            USART_DR(b) = j->data[i];
        }
        if (!wait_set(b, SR_TC, j->spin)) {
            j->where = W_TC;
            return j->status = ST_TIMEOUT;
        }
        return j->status = ST_OK;
    }
    uint32_t bit = j->cycles, t;
    pin_hi(j, 0);
    t = CYCCNT + 2 * bit;
    until(t);
    for (i = 0; i < j->n_w; i++) {
        uint32_t f = (uint32_t)j->data[i] << 1 | 0x200u, k;
        for (k = 0; k < 10; k++) {
            if (f >> k & 1u)
                pin_hi(j, 0);
            else
                pin_lo(j, 0);
            t += bit;
            until(t);
        }
    }
    return j->status = ST_OK;
}

/* ------------------------------------------------------------------ I2C: the peripheral */

#define I2C_CR1(b) R32(b)
#define I2C_DR(b) R32((b) + 0x10u)
#define I2C_SR1(b) R32((b) + 0x14u)
#define I2C_SR2(b) R32((b) + 0x18u)
#define CR1_START (1u << 8)
#define CR1_STOP (1u << 9)
#define CR1_ACK (1u << 10)
#define CR1_POS (1u << 11)
#define SR1_SB (1u << 0)
#define SR1_ADDR (1u << 1)
#define SR1_BTF (1u << 2)
#define SR1_RXNE (1u << 6)
#define SR1_TXE (1u << 7)
#define SR1_BERR (1u << 8)
#define SR1_ARLO (1u << 9)
#define SR1_AF (1u << 10)
#define SR2_BUSY (1u << 1)

/* Wait for any of `bits` in SR1; an AF (NACK), ARLO or BERR ends it early. Returns ST_OK, or the status. */
static uint32_t i2c_wait(struct job *j, uint32_t bits, uint32_t where)
{
    uint32_t b = j->base, s = j->spin, sr;
    for (;;) {
        sr = I2C_SR1(b);
        if (sr & bits)
            return ST_OK;
        if (sr & SR1_ARLO) {
            I2C_SR1(b) = ~SR1_ARLO;
            return ST_ARLO;
        }
        if (sr & SR1_BERR) {
            I2C_SR1(b) = ~SR1_BERR;
            return ST_BERR;
        }
        if (sr & SR1_AF) {
            I2C_SR1(b) = ~SR1_AF;
            return ST_NACK_DATA;
        }
        FEED();
        if (!s--) {
            j->where = where;
            return ST_TIMEOUT;
        }
    }
}

/* STOP, then wait for the hardware to clear it (the STOP has gone out) */
static void i2c_stop(struct job *j)
{
    uint32_t b = j->base, s = j->spin;
    I2C_CR1(b) |= CR1_STOP;
    while (I2C_CR1(b) & CR1_STOP) {
        FEED();
        if (!s--)
            break;
    }
}

/* START and the address byte; ST_OK once ADDR is set (not cleared yet) */
static uint32_t i2c_address(struct job *j, uint32_t rd)
{
    uint32_t b = j->base, st;
    I2C_CR1(b) |= CR1_START;
    st = i2c_wait(j, SR1_SB, W_SB);
    if (st != ST_OK)
        return st == ST_NACK_DATA ? ST_NACK_ADDR : st;
    I2C_DR(b) = (j->addr << 1) | rd;
    st = i2c_wait(j, SR1_ADDR, W_ADDR);
    return st == ST_NACK_DATA ? ST_NACK_ADDR : st;
}

static void clear_addr(uint32_t b)
{
    (void)I2C_SR1(b);
    (void)I2C_SR2(b);
}

static uint32_t i2c_periph(struct job *j)
{
    uint32_t b = j->base, st, i, n = j->n_r;
    uint8_t *d = j->data + j->n_w;
    uint32_t s = j->spin;
    while (I2C_SR2(b) & SR2_BUSY) {
        FEED();
        if (!s--) {
            j->where = W_BUSY;
            return ST_BUSY;
        }
    }
    I2C_CR1(b) &= ~(CR1_POS | CR1_ACK);
    if (j->n_w || !n) {
        st = i2c_address(j, 0);
        if (st != ST_OK)
            goto out;
        clear_addr(b);
        for (i = 0; i < j->n_w; i++) {
            st = i2c_wait(j, SR1_TXE, W_TXE);
            if (st != ST_OK) {
                if (st == ST_NACK_DATA)
                    j->acks = j->where = i ? i - 1 : 0;
                goto out;
            }
            I2C_DR(b) = j->data[i];
        }
        if (j->n_w) {
            st = i2c_wait(j, SR1_BTF, W_BTF);
            if (st != ST_OK) {
                if (st == ST_NACK_DATA)
                    j->acks = j->where = j->n_w - 1;
                goto out;
            }
            j->acks = j->n_w;
        }
        if (!n)
            goto out;
    }
    /* the read, after a (repeated) START */
    st = i2c_address(j, 1);
    if (st != ST_OK)
        goto out;
    if (n == 1) {
        I2C_CR1(b) &= ~CR1_ACK;
        clear_addr(b);
        I2C_CR1(b) |= CR1_STOP;
        st = i2c_wait(j, SR1_RXNE, W_RXNE);
        if (st == ST_OK)
            d[0] = (uint8_t)I2C_DR(b);
        goto stopped;
    }
    if (n == 2) {
        I2C_CR1(b) = (I2C_CR1(b) & ~CR1_ACK) | CR1_POS;
        clear_addr(b);
        st = i2c_wait(j, SR1_BTF, W_BTF);
        if (st != ST_OK)
            goto out;
        I2C_CR1(b) |= CR1_STOP;
        d[0] = (uint8_t)I2C_DR(b);
        d[1] = (uint8_t)I2C_DR(b);
        goto stopped;
    }
    I2C_CR1(b) |= CR1_ACK;
    clear_addr(b);
    for (i = 0; i < n;) {
        if (n - i > 3) {
            st = i2c_wait(j, SR1_RXNE, W_RXNE);
            if (st != ST_OK)
                goto out;
            d[i++] = (uint8_t)I2C_DR(b);
            continue;
        }
        /* three left: N-2 and N-1 wait in DR and the shift register */
        st = i2c_wait(j, SR1_BTF, W_BTF);
        if (st != ST_OK)
            goto out;
        I2C_CR1(b) &= ~CR1_ACK;
        d[i++] = (uint8_t)I2C_DR(b);
        st = i2c_wait(j, SR1_BTF, W_BTF);
        if (st != ST_OK)
            goto out;
        I2C_CR1(b) |= CR1_STOP;
        d[i++] = (uint8_t)I2C_DR(b);
        d[i++] = (uint8_t)I2C_DR(b);
    }
stopped:
    s = j->spin;
    while (I2C_CR1(b) & CR1_STOP) {
        FEED();
        if (!s--)
            break;
    }
    I2C_CR1(b) &= ~CR1_POS;
    return st;
out:
    i2c_stop(j);
    I2C_CR1(b) &= ~(CR1_POS | CR1_ACK);
    return st;
}

/* ------------------------------------------------------------------ I2C: the bit-bang */

/* SCL pin 0, SDA pin 1, both open drain (high = let go onto the pull-up). A half clock is `cycles`. SCL let go
 * waits for it to read high, so a device stretching the clock is waited for. */
static uint32_t scl_up(struct job *j)
{
    uint32_t s = j->spin;
    pin_hi(j, 0);
    while (!pin_in(j, 0)) {
        FEED();
        if (!s--) {
            j->where = W_SCL;
            return 0;
        }
    }
    return 1;
}

static void half(const struct job *j)
{
    until(CYCCNT + j->cycles);
}

/* One bit out (SDA set while SCL is low), and SDA as read while SCL is high */
static uint32_t bb_bit(struct job *j, uint32_t v, uint32_t *in)
{
    if (v)
        pin_hi(j, 1);
    else
        pin_lo(j, 1);
    half(j);
    if (!scl_up(j))
        return 0;
    half(j);
    *in = pin_in(j, 1);
    pin_lo(j, 0);
    return 1;
}

/* A byte out, MSB first, then the ACK bit: 1 for an ACK. 2 when SCL never came up. */
static uint32_t bb_byte_out(struct job *j, uint32_t v)
{
    uint32_t k, in;
    for (k = 0; k < 8; k++)
        if (!bb_bit(j, v >> (7 - k) & 1u, &in))
            return 2;
    if (!bb_bit(j, 1, &in))
        return 2;
    return in == 0;
}

static uint32_t bb_start(struct job *j)
{
    pin_hi(j, 1);
    if (!scl_up(j))
        return 0;
    half(j);
    pin_lo(j, 1);
    half(j);
    pin_lo(j, 0);
    return 1;
}

static void bb_stop(struct job *j)
{
    pin_lo(j, 1);
    half(j);
    scl_up(j);
    half(j);
    pin_hi(j, 1);
    half(j);
}

static uint32_t i2c_bang(struct job *j)
{
    uint32_t i, k, r, in, n = j->n_r, st = ST_OK;
    uint8_t *d = j->data + j->n_w;
    /* the bus should be idle: SDA high with SCL let go */
    pin_hi(j, 0);
    pin_hi(j, 1);
    half(j);
    if (!pin_in(j, 1) || !pin_in(j, 0)) {
        j->where = W_BUSY;
        return ST_BUSY;
    }
    if (j->n_w || !n) {
        if (!bb_start(j))
            return ST_TIMEOUT;
        r = bb_byte_out(j, j->addr << 1);
        if (r != 1) {
            st = r == 2 ? ST_TIMEOUT : ST_NACK_ADDR;
            goto stop;
        }
        for (i = 0; i < j->n_w; i++) {
            r = bb_byte_out(j, j->data[i]);
            if (r != 1) {
                st = r == 2 ? ST_TIMEOUT : ST_NACK_DATA;
                j->where = i;
                goto stop;
            }
            j->acks = i + 1;
        }
        if (!n)
            goto stop;
    }
    if (!bb_start(j))
        return ST_TIMEOUT;
    r = bb_byte_out(j, j->addr << 1 | 1u);
    if (r != 1) {
        st = r == 2 ? ST_TIMEOUT : ST_NACK_ADDR;
        goto stop;
    }
    for (i = 0; i < n; i++) {
        uint32_t v = 0;
        for (k = 0; k < 8; k++) {
            if (!bb_bit(j, 1, &in)) {
                st = ST_TIMEOUT;
                goto stop;
            }
            v = v << 1 | in;
        }
        d[i] = (uint8_t)v;
        /* ACK all but the last */
        if (!bb_bit(j, i + 1 == n, &in)) {
            st = ST_TIMEOUT;
            goto stop;
        }
    }
stop:
    bb_stop(j);
    return st;
}

static uint32_t do_i2c_xfer(struct job *j)
{
    j->acks = 0;
    return j->status = j->base ? i2c_periph(j) : i2c_bang(j);
}

/* Every address 0x08-0x77 with write and nothing after: data[a / 8] bit a % 8 set when it ACKed. A bus error
 * stops the scan (status says which, `addr` the address it was at). */
static uint32_t do_i2c_scan(struct job *j)
{
    uint32_t a, st, k;
    for (k = 0; k < 16; k++)
        j->data[k] = 0;
    j->n_w = 0;
    j->n_r = 0;
    for (a = 0x08; a < 0x78; a++) {
        j->addr = a;
        st = j->base ? i2c_periph(j) : i2c_bang(j);
        if (st == ST_OK)
            j->data[a >> 3] |= (uint8_t)(1u << (a & 7u));
        else if (st != ST_NACK_ADDR)
            return j->status = st;
    }
    return j->status = ST_OK;
}

/* ------------------------------------------------------------------ SPI */

#define SPI_SR(b) R32((b) + 0x08u)
#define SPI_DR(b) R32((b) + 0x0Cu)
#define SPI_RXNE (1u << 0)
#define SPI_TXE (1u << 1)
#define SPI_BSY (1u << 7)

/* Mode 0, MSB first: CS low, n_w bytes out then n_r bytes in (0x00 out while reading), CS high. Peripheral: CS is
 * pin 0 on GPIO, the rest the SPI's own AF pins. Bit-bang: CS 0, SCK 1, MOSI 2, MISO 3, MISO read while SCK is
 * high. */
static uint32_t do_spi_xfer(struct job *j)
{
    uint32_t b = j->base, i, n = j->n_w + j->n_r, st = ST_OK;
    pin_lo(j, 0);
    if (b) {
        (void)SPI_DR(b);
        for (i = 0; i < n; i++) {
            if (!wait_set(b + 0x08u, SPI_TXE, j->spin)) {
                j->where = W_TXE;
                st = ST_TIMEOUT;
                break;
            }
            SPI_DR(b) = i < j->n_w ? j->data[i] : 0u;
            if (!wait_set(b + 0x08u, SPI_RXNE, j->spin)) {
                j->where = W_RXNE;
                st = ST_TIMEOUT;
                break;
            }
            uint32_t v = SPI_DR(b);
            if (i >= j->n_w)
                j->data[i] = (uint8_t)v;
        }
        uint32_t s = j->spin;
        while (SPI_SR(b) & SPI_BSY) {
            FEED();
            if (!s--) {
                j->where = W_BSY;
                st = ST_TIMEOUT;
                break;
            }
        }
    } else {
        pin_lo(j, 1);
        half(j);
        for (i = 0; i < n; i++) {
            uint32_t o = i < j->n_w ? j->data[i] : 0u, v = 0, k;
            for (k = 0; k < 8; k++) {
                if (o >> (7 - k) & 1u)
                    pin_hi(j, 2);
                else
                    pin_lo(j, 2);
                half(j);
                pin_hi(j, 1);
                v = v << 1 | pin_in(j, 3);
                half(j);
                pin_lo(j, 1);
            }
            if (i >= j->n_w)
                j->data[i] = (uint8_t)v;
        }
        half(j);
        pin_lo(j, 2);
    }
    pin_hi(j, 0);
    return j->status = st;
}

/* ------------------------------------------------------------------ the entry points: each times itself */

__attribute__((used)) uint32_t uart_tx(struct job *j)
{
    uint32_t t0 = CYCCNT, st = do_uart_tx(j);
    j->took = CYCCNT - t0;
    return st;
}

__attribute__((used)) uint32_t i2c_xfer(struct job *j)
{
    uint32_t t0 = CYCCNT, st = do_i2c_xfer(j);
    j->took = CYCCNT - t0;
    return st;
}

__attribute__((used)) uint32_t i2c_scan(struct job *j)
{
    uint32_t t0 = CYCCNT, st = do_i2c_scan(j);
    j->took = CYCCNT - t0;
    return st;
}

__attribute__((used)) uint32_t spi_xfer(struct job *j)
{
    uint32_t t0 = CYCCNT, st = do_spi_xfer(j);
    j->took = CYCCNT - t0;
    return st;
}

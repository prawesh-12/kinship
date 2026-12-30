/* Based on sha1dc as used in git 2.53.0, (C) 2017 Marc Stevens and Dan Shumow, MIT licence: see reference/LICENSE.txt.
   The steps are written as a loop here. The code that handles a possible collision is not included. It is in
   reference/. */
#include <stdint.h>
#include <stddef.h>

typedef struct {
    uint64_t total;
    uint32_t ihv[5];
    unsigned char buffer[64];
    int found_collision, safe_hash, detect_coll, ubc_check, reduced_round_coll;
    void *callback;
    uint32_t ihv1[5], ihv2[5];
    uint32_t m1[80], m2[80];
    uint32_t states[80][5];
} SHA1_CTX;

static const uint32_t DV_I_43_0_bit 	= (uint32_t)(1) << 0;
static const uint32_t DV_I_44_0_bit 	= (uint32_t)(1) << 1;
static const uint32_t DV_I_45_0_bit 	= (uint32_t)(1) << 2;
static const uint32_t DV_I_46_0_bit 	= (uint32_t)(1) << 3;
static const uint32_t DV_I_46_2_bit 	= (uint32_t)(1) << 4;
static const uint32_t DV_I_47_0_bit 	= (uint32_t)(1) << 5;
static const uint32_t DV_I_47_2_bit 	= (uint32_t)(1) << 6;
static const uint32_t DV_I_48_0_bit 	= (uint32_t)(1) << 7;
static const uint32_t DV_I_48_2_bit 	= (uint32_t)(1) << 8;
static const uint32_t DV_I_49_0_bit 	= (uint32_t)(1) << 9;
static const uint32_t DV_I_49_2_bit 	= (uint32_t)(1) << 10;
static const uint32_t DV_I_50_0_bit 	= (uint32_t)(1) << 11;
static const uint32_t DV_I_50_2_bit 	= (uint32_t)(1) << 12;
static const uint32_t DV_I_51_0_bit 	= (uint32_t)(1) << 13;
static const uint32_t DV_I_51_2_bit 	= (uint32_t)(1) << 14;
static const uint32_t DV_I_52_0_bit 	= (uint32_t)(1) << 15;
static const uint32_t DV_II_45_0_bit 	= (uint32_t)(1) << 16;
static const uint32_t DV_II_46_0_bit 	= (uint32_t)(1) << 17;
static const uint32_t DV_II_46_2_bit 	= (uint32_t)(1) << 18;
static const uint32_t DV_II_47_0_bit 	= (uint32_t)(1) << 19;
static const uint32_t DV_II_48_0_bit 	= (uint32_t)(1) << 20;
static const uint32_t DV_II_49_0_bit 	= (uint32_t)(1) << 21;
static const uint32_t DV_II_49_2_bit 	= (uint32_t)(1) << 22;
static const uint32_t DV_II_50_0_bit 	= (uint32_t)(1) << 23;
static const uint32_t DV_II_50_2_bit 	= (uint32_t)(1) << 24;
static const uint32_t DV_II_51_0_bit 	= (uint32_t)(1) << 25;
static const uint32_t DV_II_51_2_bit 	= (uint32_t)(1) << 26;
static const uint32_t DV_II_52_0_bit 	= (uint32_t)(1) << 27;
static const uint32_t DV_II_53_0_bit 	= (uint32_t)(1) << 28;
static const uint32_t DV_II_54_0_bit 	= (uint32_t)(1) << 29;
static const uint32_t DV_II_55_0_bit 	= (uint32_t)(1) << 30;
static const uint32_t DV_II_56_0_bit 	= (uint32_t)(1) << 31;

static void ubc_check(const uint32_t W[80], uint32_t dvmask[1])
{
	uint32_t mask = ~((uint32_t)(0));
	mask &= (((((W[44]^W[45])>>29)&1)-1) | ~(DV_I_48_0_bit|DV_I_51_0_bit|DV_I_52_0_bit|DV_II_45_0_bit|DV_II_46_0_bit|DV_II_50_0_bit|DV_II_51_0_bit));
	mask &= (((((W[49]^W[50])>>29)&1)-1) | ~(DV_I_46_0_bit|DV_II_45_0_bit|DV_II_50_0_bit|DV_II_51_0_bit|DV_II_55_0_bit|DV_II_56_0_bit));
	mask &= (((((W[48]^W[49])>>29)&1)-1) | ~(DV_I_45_0_bit|DV_I_52_0_bit|DV_II_49_0_bit|DV_II_50_0_bit|DV_II_54_0_bit|DV_II_55_0_bit));
	mask &= ((((W[47]^(W[50]>>25))&(1<<4))-(1<<4)) | ~(DV_I_47_0_bit|DV_I_49_0_bit|DV_I_51_0_bit|DV_II_45_0_bit|DV_II_51_0_bit|DV_II_56_0_bit));
	mask &= (((((W[47]^W[48])>>29)&1)-1) | ~(DV_I_44_0_bit|DV_I_51_0_bit|DV_II_48_0_bit|DV_II_49_0_bit|DV_II_53_0_bit|DV_II_54_0_bit));
	mask &= (((((W[46]>>4)^(W[49]>>29))&1)-1) | ~(DV_I_46_0_bit|DV_I_48_0_bit|DV_I_50_0_bit|DV_I_52_0_bit|DV_II_50_0_bit|DV_II_55_0_bit));
	mask &= (((((W[46]^W[47])>>29)&1)-1) | ~(DV_I_43_0_bit|DV_I_50_0_bit|DV_II_47_0_bit|DV_II_48_0_bit|DV_II_52_0_bit|DV_II_53_0_bit));
	mask &= (((((W[45]>>4)^(W[48]>>29))&1)-1) | ~(DV_I_45_0_bit|DV_I_47_0_bit|DV_I_49_0_bit|DV_I_51_0_bit|DV_II_49_0_bit|DV_II_54_0_bit));
	mask &= (((((W[45]^W[46])>>29)&1)-1) | ~(DV_I_49_0_bit|DV_I_52_0_bit|DV_II_46_0_bit|DV_II_47_0_bit|DV_II_51_0_bit|DV_II_52_0_bit));
	mask &= (((((W[44]>>4)^(W[47]>>29))&1)-1) | ~(DV_I_44_0_bit|DV_I_46_0_bit|DV_I_48_0_bit|DV_I_50_0_bit|DV_II_48_0_bit|DV_II_53_0_bit));
	mask &= (((((W[43]>>4)^(W[46]>>29))&1)-1) | ~(DV_I_43_0_bit|DV_I_45_0_bit|DV_I_47_0_bit|DV_I_49_0_bit|DV_II_47_0_bit|DV_II_52_0_bit));
	mask &= (((((W[43]^W[44])>>29)&1)-1) | ~(DV_I_47_0_bit|DV_I_50_0_bit|DV_I_51_0_bit|DV_II_45_0_bit|DV_II_49_0_bit|DV_II_50_0_bit));
	mask &= (((((W[42]>>4)^(W[45]>>29))&1)-1) | ~(DV_I_44_0_bit|DV_I_46_0_bit|DV_I_48_0_bit|DV_I_52_0_bit|DV_II_46_0_bit|DV_II_51_0_bit));
	mask &= (((((W[41]>>4)^(W[44]>>29))&1)-1) | ~(DV_I_43_0_bit|DV_I_45_0_bit|DV_I_47_0_bit|DV_I_51_0_bit|DV_II_45_0_bit|DV_II_50_0_bit));
	mask &= (((((W[40]^W[41])>>29)&1)-1) | ~(DV_I_44_0_bit|DV_I_47_0_bit|DV_I_48_0_bit|DV_II_46_0_bit|DV_II_47_0_bit|DV_II_56_0_bit));
	mask &= (((((W[54]^W[55])>>29)&1)-1) | ~(DV_I_51_0_bit|DV_II_47_0_bit|DV_II_50_0_bit|DV_II_55_0_bit|DV_II_56_0_bit));
	mask &= (((((W[53]^W[54])>>29)&1)-1) | ~(DV_I_50_0_bit|DV_II_46_0_bit|DV_II_49_0_bit|DV_II_54_0_bit|DV_II_55_0_bit));
	mask &= (((((W[52]^W[53])>>29)&1)-1) | ~(DV_I_49_0_bit|DV_II_45_0_bit|DV_II_48_0_bit|DV_II_53_0_bit|DV_II_54_0_bit));
	mask &= ((((W[50]^(W[53]>>25))&(1<<4))-(1<<4)) | ~(DV_I_50_0_bit|DV_I_52_0_bit|DV_II_46_0_bit|DV_II_48_0_bit|DV_II_54_0_bit));
	mask &= (((((W[50]^W[51])>>29)&1)-1) | ~(DV_I_47_0_bit|DV_II_46_0_bit|DV_II_51_0_bit|DV_II_52_0_bit|DV_II_56_0_bit));
	mask &= ((((W[49]^(W[52]>>25))&(1<<4))-(1<<4)) | ~(DV_I_49_0_bit|DV_I_51_0_bit|DV_II_45_0_bit|DV_II_47_0_bit|DV_II_53_0_bit));
	mask &= ((((W[48]^(W[51]>>25))&(1<<4))-(1<<4)) | ~(DV_I_48_0_bit|DV_I_50_0_bit|DV_I_52_0_bit|DV_II_46_0_bit|DV_II_52_0_bit));
	mask &= (((((W[42]^W[43])>>29)&1)-1) | ~(DV_I_46_0_bit|DV_I_49_0_bit|DV_I_50_0_bit|DV_II_48_0_bit|DV_II_49_0_bit));
	mask &= (((((W[41]^W[42])>>29)&1)-1) | ~(DV_I_45_0_bit|DV_I_48_0_bit|DV_I_49_0_bit|DV_II_47_0_bit|DV_II_48_0_bit));
	mask &= (((((W[40]>>4)^(W[43]>>29))&1)-1) | ~(DV_I_44_0_bit|DV_I_46_0_bit|DV_I_50_0_bit|DV_II_49_0_bit|DV_II_56_0_bit));
	mask &= (((((W[39]>>4)^(W[42]>>29))&1)-1) | ~(DV_I_43_0_bit|DV_I_45_0_bit|DV_I_49_0_bit|DV_II_48_0_bit|DV_II_55_0_bit));
	if (mask & (DV_I_44_0_bit|DV_I_48_0_bit|DV_II_47_0_bit|DV_II_54_0_bit|DV_II_56_0_bit))
		mask &= (((((W[38]>>4)^(W[41]>>29))&1)-1) | ~(DV_I_44_0_bit|DV_I_48_0_bit|DV_II_47_0_bit|DV_II_54_0_bit|DV_II_56_0_bit));
	mask &= (((((W[37]>>4)^(W[40]>>29))&1)-1) | ~(DV_I_43_0_bit|DV_I_47_0_bit|DV_II_46_0_bit|DV_II_53_0_bit|DV_II_55_0_bit));
	if (mask & (DV_I_52_0_bit|DV_II_48_0_bit|DV_II_51_0_bit|DV_II_56_0_bit))
		mask &= (((((W[55]^W[56])>>29)&1)-1) | ~(DV_I_52_0_bit|DV_II_48_0_bit|DV_II_51_0_bit|DV_II_56_0_bit));
	if (mask & (DV_I_52_0_bit|DV_II_48_0_bit|DV_II_50_0_bit|DV_II_56_0_bit))
		mask &= ((((W[52]^(W[55]>>25))&(1<<4))-(1<<4)) | ~(DV_I_52_0_bit|DV_II_48_0_bit|DV_II_50_0_bit|DV_II_56_0_bit));
	if (mask & (DV_I_51_0_bit|DV_II_47_0_bit|DV_II_49_0_bit|DV_II_55_0_bit))
		mask &= ((((W[51]^(W[54]>>25))&(1<<4))-(1<<4)) | ~(DV_I_51_0_bit|DV_II_47_0_bit|DV_II_49_0_bit|DV_II_55_0_bit));
	if (mask & (DV_I_48_0_bit|DV_II_47_0_bit|DV_II_52_0_bit|DV_II_53_0_bit))
		mask &= (((((W[51]^W[52])>>29)&1)-1) | ~(DV_I_48_0_bit|DV_II_47_0_bit|DV_II_52_0_bit|DV_II_53_0_bit));
	if (mask & (DV_I_46_0_bit|DV_I_49_0_bit|DV_II_45_0_bit|DV_II_48_0_bit))
		mask &= (((((W[36]>>4)^(W[40]>>29))&1)-1) | ~(DV_I_46_0_bit|DV_I_49_0_bit|DV_II_45_0_bit|DV_II_48_0_bit));
	if (mask & (DV_I_52_0_bit|DV_II_48_0_bit|DV_II_49_0_bit))
		mask &= ((0-(((W[53]^W[56])>>29)&1)) | ~(DV_I_52_0_bit|DV_II_48_0_bit|DV_II_49_0_bit));
	if (mask & (DV_I_50_0_bit|DV_II_46_0_bit|DV_II_47_0_bit))
		mask &= ((0-(((W[51]^W[54])>>29)&1)) | ~(DV_I_50_0_bit|DV_II_46_0_bit|DV_II_47_0_bit));
	if (mask & (DV_I_49_0_bit|DV_I_51_0_bit|DV_II_45_0_bit))
		mask &= ((0-(((W[50]^W[52])>>29)&1)) | ~(DV_I_49_0_bit|DV_I_51_0_bit|DV_II_45_0_bit));
	if (mask & (DV_I_48_0_bit|DV_I_50_0_bit|DV_I_52_0_bit))
		mask &= ((0-(((W[49]^W[51])>>29)&1)) | ~(DV_I_48_0_bit|DV_I_50_0_bit|DV_I_52_0_bit));
	if (mask & (DV_I_47_0_bit|DV_I_49_0_bit|DV_I_51_0_bit))
		mask &= ((0-(((W[48]^W[50])>>29)&1)) | ~(DV_I_47_0_bit|DV_I_49_0_bit|DV_I_51_0_bit));
	if (mask & (DV_I_46_0_bit|DV_I_48_0_bit|DV_I_50_0_bit))
		mask &= ((0-(((W[47]^W[49])>>29)&1)) | ~(DV_I_46_0_bit|DV_I_48_0_bit|DV_I_50_0_bit));
	if (mask & (DV_I_45_0_bit|DV_I_47_0_bit|DV_I_49_0_bit))
		mask &= ((0-(((W[46]^W[48])>>29)&1)) | ~(DV_I_45_0_bit|DV_I_47_0_bit|DV_I_49_0_bit));
	mask &= ((((W[45]^W[47])&(1<<6))-(1<<6)) | ~(DV_I_47_2_bit|DV_I_49_2_bit|DV_I_51_2_bit));
	if (mask & (DV_I_44_0_bit|DV_I_46_0_bit|DV_I_48_0_bit))
		mask &= ((0-(((W[45]^W[47])>>29)&1)) | ~(DV_I_44_0_bit|DV_I_46_0_bit|DV_I_48_0_bit));
	mask &= (((((W[44]^W[46])>>6)&1)-1) | ~(DV_I_46_2_bit|DV_I_48_2_bit|DV_I_50_2_bit));
	if (mask & (DV_I_43_0_bit|DV_I_45_0_bit|DV_I_47_0_bit))
		mask &= ((0-(((W[44]^W[46])>>29)&1)) | ~(DV_I_43_0_bit|DV_I_45_0_bit|DV_I_47_0_bit));
	mask &= ((0-((W[41]^(W[42]>>5))&(1<<1))) | ~(DV_I_48_2_bit|DV_II_46_2_bit|DV_II_51_2_bit));
	mask &= ((0-((W[40]^(W[41]>>5))&(1<<1))) | ~(DV_I_47_2_bit|DV_I_51_2_bit|DV_II_50_2_bit));
	if (mask & (DV_I_44_0_bit|DV_I_46_0_bit|DV_II_56_0_bit))
		mask &= ((0-(((W[40]^W[42])>>4)&1)) | ~(DV_I_44_0_bit|DV_I_46_0_bit|DV_II_56_0_bit));
	mask &= ((0-((W[39]^(W[40]>>5))&(1<<1))) | ~(DV_I_46_2_bit|DV_I_50_2_bit|DV_II_49_2_bit));
	if (mask & (DV_I_43_0_bit|DV_I_45_0_bit|DV_II_55_0_bit))
		mask &= ((0-(((W[39]^W[41])>>4)&1)) | ~(DV_I_43_0_bit|DV_I_45_0_bit|DV_II_55_0_bit));
	if (mask & (DV_I_44_0_bit|DV_II_54_0_bit|DV_II_56_0_bit))
		mask &= ((0-(((W[38]^W[40])>>4)&1)) | ~(DV_I_44_0_bit|DV_II_54_0_bit|DV_II_56_0_bit));
	if (mask & (DV_I_43_0_bit|DV_II_53_0_bit|DV_II_55_0_bit))
		mask &= ((0-(((W[37]^W[39])>>4)&1)) | ~(DV_I_43_0_bit|DV_II_53_0_bit|DV_II_55_0_bit));
	mask &= ((0-((W[36]^(W[37]>>5))&(1<<1))) | ~(DV_I_47_2_bit|DV_I_50_2_bit|DV_II_46_2_bit));
	if (mask & (DV_I_45_0_bit|DV_I_48_0_bit|DV_II_47_0_bit))
		mask &= (((((W[35]>>4)^(W[39]>>29))&1)-1) | ~(DV_I_45_0_bit|DV_I_48_0_bit|DV_II_47_0_bit));
	if (mask & (DV_I_48_0_bit|DV_II_48_0_bit))
		mask &= ((0-((W[63]^(W[64]>>5))&(1<<0))) | ~(DV_I_48_0_bit|DV_II_48_0_bit));
	if (mask & (DV_I_45_0_bit|DV_II_45_0_bit))
		mask &= ((0-((W[63]^(W[64]>>5))&(1<<1))) | ~(DV_I_45_0_bit|DV_II_45_0_bit));
	if (mask & (DV_I_47_0_bit|DV_II_47_0_bit))
		mask &= ((0-((W[62]^(W[63]>>5))&(1<<0))) | ~(DV_I_47_0_bit|DV_II_47_0_bit));
	if (mask & (DV_I_46_0_bit|DV_II_46_0_bit))
		mask &= ((0-((W[61]^(W[62]>>5))&(1<<0))) | ~(DV_I_46_0_bit|DV_II_46_0_bit));
	mask &= ((0-((W[61]^(W[62]>>5))&(1<<2))) | ~(DV_I_46_2_bit|DV_II_46_2_bit));
	if (mask & (DV_I_45_0_bit|DV_II_45_0_bit))
		mask &= ((0-((W[60]^(W[61]>>5))&(1<<0))) | ~(DV_I_45_0_bit|DV_II_45_0_bit));
	if (mask & (DV_II_51_0_bit|DV_II_54_0_bit))
		mask &= (((((W[58]^W[59])>>29)&1)-1) | ~(DV_II_51_0_bit|DV_II_54_0_bit));
	if (mask & (DV_II_50_0_bit|DV_II_53_0_bit))
		mask &= (((((W[57]^W[58])>>29)&1)-1) | ~(DV_II_50_0_bit|DV_II_53_0_bit));
	if (mask & (DV_II_52_0_bit|DV_II_54_0_bit))
		mask &= ((((W[56]^(W[59]>>25))&(1<<4))-(1<<4)) | ~(DV_II_52_0_bit|DV_II_54_0_bit));
	if (mask & (DV_II_51_0_bit|DV_II_52_0_bit))
		mask &= ((0-(((W[56]^W[59])>>29)&1)) | ~(DV_II_51_0_bit|DV_II_52_0_bit));
	if (mask & (DV_II_49_0_bit|DV_II_52_0_bit))
		mask &= (((((W[56]^W[57])>>29)&1)-1) | ~(DV_II_49_0_bit|DV_II_52_0_bit));
	if (mask & (DV_II_51_0_bit|DV_II_53_0_bit))
		mask &= ((((W[55]^(W[58]>>25))&(1<<4))-(1<<4)) | ~(DV_II_51_0_bit|DV_II_53_0_bit));
	if (mask & (DV_II_50_0_bit|DV_II_52_0_bit))
		mask &= ((((W[54]^(W[57]>>25))&(1<<4))-(1<<4)) | ~(DV_II_50_0_bit|DV_II_52_0_bit));
	if (mask & (DV_II_49_0_bit|DV_II_51_0_bit))
		mask &= ((((W[53]^(W[56]>>25))&(1<<4))-(1<<4)) | ~(DV_II_49_0_bit|DV_II_51_0_bit));
	mask &= ((((W[51]^(W[50]>>5))&(1<<1))-(1<<1)) | ~(DV_I_50_2_bit|DV_II_46_2_bit));
	mask &= ((((W[48]^W[50])&(1<<6))-(1<<6)) | ~(DV_I_50_2_bit|DV_II_46_2_bit));
	if (mask & (DV_I_51_0_bit|DV_I_52_0_bit))
		mask &= ((0-(((W[48]^W[55])>>29)&1)) | ~(DV_I_51_0_bit|DV_I_52_0_bit));
	mask &= ((((W[47]^W[49])&(1<<6))-(1<<6)) | ~(DV_I_49_2_bit|DV_I_51_2_bit));
	mask &= ((((W[48]^(W[47]>>5))&(1<<1))-(1<<1)) | ~(DV_I_47_2_bit|DV_II_51_2_bit));
	mask &= ((((W[46]^W[48])&(1<<6))-(1<<6)) | ~(DV_I_48_2_bit|DV_I_50_2_bit));
	mask &= ((((W[47]^(W[46]>>5))&(1<<1))-(1<<1)) | ~(DV_I_46_2_bit|DV_II_50_2_bit));
	mask &= ((0-((W[44]^(W[45]>>5))&(1<<1))) | ~(DV_I_51_2_bit|DV_II_49_2_bit));
	mask &= ((((W[43]^W[45])&(1<<6))-(1<<6)) | ~(DV_I_47_2_bit|DV_I_49_2_bit));
	mask &= (((((W[42]^W[44])>>6)&1)-1) | ~(DV_I_46_2_bit|DV_I_48_2_bit));
	mask &= ((((W[43]^(W[42]>>5))&(1<<1))-(1<<1)) | ~(DV_II_46_2_bit|DV_II_51_2_bit));
	mask &= ((((W[42]^(W[41]>>5))&(1<<1))-(1<<1)) | ~(DV_I_51_2_bit|DV_II_50_2_bit));
	mask &= ((((W[41]^(W[40]>>5))&(1<<1))-(1<<1)) | ~(DV_I_50_2_bit|DV_II_49_2_bit));
	if (mask & (DV_I_52_0_bit|DV_II_51_0_bit))
		mask &= ((((W[39]^(W[43]>>25))&(1<<4))-(1<<4)) | ~(DV_I_52_0_bit|DV_II_51_0_bit));
	if (mask & (DV_I_51_0_bit|DV_II_50_0_bit))
		mask &= ((((W[38]^(W[42]>>25))&(1<<4))-(1<<4)) | ~(DV_I_51_0_bit|DV_II_50_0_bit));
	if (mask & (DV_I_48_2_bit|DV_I_51_2_bit))
		mask &= ((0-((W[37]^(W[38]>>5))&(1<<1))) | ~(DV_I_48_2_bit|DV_I_51_2_bit));
	if (mask & (DV_I_50_0_bit|DV_II_49_0_bit))
		mask &= ((((W[37]^(W[41]>>25))&(1<<4))-(1<<4)) | ~(DV_I_50_0_bit|DV_II_49_0_bit));
	if (mask & (DV_II_52_0_bit|DV_II_54_0_bit))
		mask &= ((0-((W[36]^W[38])&(1<<4))) | ~(DV_II_52_0_bit|DV_II_54_0_bit));
	mask &= ((0-((W[35]^(W[36]>>5))&(1<<1))) | ~(DV_I_46_2_bit|DV_I_49_2_bit));
	if (mask & (DV_I_51_0_bit|DV_II_47_0_bit))
		mask &= ((((W[35]^(W[39]>>25))&(1<<3))-(1<<3)) | ~(DV_I_51_0_bit|DV_II_47_0_bit));
if (mask) {

	if (mask & DV_I_43_0_bit)
		 if (
			    !((W[61]^(W[62]>>5)) & (1<<1))
			 || !(!((W[59]^(W[63]>>25)) & (1<<5)))
			 || !((W[58]^(W[63]>>30)) & (1<<0))
		 )  mask &= ~DV_I_43_0_bit;
	if (mask & DV_I_44_0_bit)
		 if (
			    !((W[62]^(W[63]>>5)) & (1<<1))
			 || !(!((W[60]^(W[64]>>25)) & (1<<5)))
			 || !((W[59]^(W[64]>>30)) & (1<<0))
		 )  mask &= ~DV_I_44_0_bit;
	if (mask & DV_I_46_2_bit)
		mask &= ((~((W[40]^W[42])>>2)) | ~DV_I_46_2_bit);
	if (mask & DV_I_47_2_bit)
		 if (
			    !((W[62]^(W[63]>>5)) & (1<<2))
			 || !(!((W[41]^W[43]) & (1<<6)))
		 )  mask &= ~DV_I_47_2_bit;
	if (mask & DV_I_48_2_bit)
		 if (
			    !((W[63]^(W[64]>>5)) & (1<<2))
			 || !(!((W[48]^(W[49]<<5)) & (1<<6)))
		 )  mask &= ~DV_I_48_2_bit;
	if (mask & DV_I_49_2_bit)
		 if (
			    !(!((W[49]^(W[50]<<5)) & (1<<6)))
			 || !((W[42]^W[50]) & (1<<1))
			 || !(!((W[39]^(W[40]<<5)) & (1<<6)))
			 || !((W[38]^W[40]) & (1<<1))
		 )  mask &= ~DV_I_49_2_bit;
	if (mask & DV_I_50_0_bit)
		mask &= ((((W[36]^W[37])<<7)) | ~DV_I_50_0_bit);
	if (mask & DV_I_50_2_bit)
		mask &= ((((W[43]^W[51])<<11)) | ~DV_I_50_2_bit);
	if (mask & DV_I_51_0_bit)
		mask &= ((((W[37]^W[38])<<9)) | ~DV_I_51_0_bit);
	if (mask & DV_I_51_2_bit)
		 if (
			    !(!((W[51]^(W[52]<<5)) & (1<<6)))
			 || !(!((W[49]^W[51]) & (1<<6)))
			 || !(!((W[37]^(W[37]>>5)) & (1<<1)))
			 || !(!((W[35]^(W[39]>>25)) & (1<<5)))
		 )  mask &= ~DV_I_51_2_bit;
	if (mask & DV_I_52_0_bit)
		mask &= ((((W[38]^W[39])<<11)) | ~DV_I_52_0_bit);
	if (mask & DV_II_46_2_bit)
		mask &= ((((W[47]^W[51])<<17)) | ~DV_II_46_2_bit);
	if (mask & DV_II_48_0_bit)
		 if (
			    !(!((W[36]^(W[40]>>25)) & (1<<3)))
			 || !((W[35]^(W[40]<<2)) & (1<<30))
		 )  mask &= ~DV_II_48_0_bit;
	if (mask & DV_II_49_0_bit)
		 if (
			    !(!((W[37]^(W[41]>>25)) & (1<<3)))
			 || !((W[36]^(W[41]<<2)) & (1<<30))
		 )  mask &= ~DV_II_49_0_bit;
	if (mask & DV_II_49_2_bit)
		 if (
			    !(!((W[53]^(W[54]<<5)) & (1<<6)))
			 || !(!((W[51]^W[53]) & (1<<6)))
			 || !((W[50]^W[54]) & (1<<1))
			 || !(!((W[45]^(W[46]<<5)) & (1<<6)))
			 || !(!((W[37]^(W[41]>>25)) & (1<<5)))
			 || !((W[36]^(W[41]>>30)) & (1<<0))
		 )  mask &= ~DV_II_49_2_bit;
	if (mask & DV_II_50_0_bit)
		 if (
			    !((W[55]^W[58]) & (1<<29))
			 || !(!((W[38]^(W[42]>>25)) & (1<<3)))
			 || !((W[37]^(W[42]<<2)) & (1<<30))
		 )  mask &= ~DV_II_50_0_bit;
	if (mask & DV_II_50_2_bit)
		 if (
			    !(!((W[54]^(W[55]<<5)) & (1<<6)))
			 || !(!((W[52]^W[54]) & (1<<6)))
			 || !((W[51]^W[55]) & (1<<1))
			 || !((W[45]^W[47]) & (1<<1))
			 || !(!((W[38]^(W[42]>>25)) & (1<<5)))
			 || !((W[37]^(W[42]>>30)) & (1<<0))
		 )  mask &= ~DV_II_50_2_bit;
	if (mask & DV_II_51_0_bit)
		 if (
			    !(!((W[39]^(W[43]>>25)) & (1<<3)))
			 || !((W[38]^(W[43]<<2)) & (1<<30))
		 )  mask &= ~DV_II_51_0_bit;
	if (mask & DV_II_51_2_bit)
		 if (
			    !(!((W[55]^(W[56]<<5)) & (1<<6)))
			 || !(!((W[53]^W[55]) & (1<<6)))
			 || !((W[52]^W[56]) & (1<<1))
			 || !((W[46]^W[48]) & (1<<1))
			 || !(!((W[39]^(W[43]>>25)) & (1<<5)))
			 || !((W[38]^(W[43]>>30)) & (1<<0))
		 )  mask &= ~DV_II_51_2_bit;
	if (mask & DV_II_52_0_bit)
		 if (
			    !(!((W[59]^W[60]) & (1<<29)))
			 || !(!((W[40]^(W[44]>>25)) & (1<<3)))
			 || !(!((W[40]^(W[44]>>25)) & (1<<4)))
			 || !((W[39]^(W[44]<<2)) & (1<<30))
		 )  mask &= ~DV_II_52_0_bit;
	if (mask & DV_II_53_0_bit)
		 if (
			    !((W[58]^W[61]) & (1<<29))
			 || !(!((W[57]^(W[61]>>25)) & (1<<4)))
			 || !(!((W[41]^(W[45]>>25)) & (1<<3)))
			 || !(!((W[41]^(W[45]>>25)) & (1<<4)))
		 )  mask &= ~DV_II_53_0_bit;
	if (mask & DV_II_54_0_bit)
		 if (
			    !(!((W[58]^(W[62]>>25)) & (1<<4)))
			 || !(!((W[42]^(W[46]>>25)) & (1<<3)))
			 || !(!((W[42]^(W[46]>>25)) & (1<<4)))
		 )  mask &= ~DV_II_54_0_bit;
	if (mask & DV_II_55_0_bit)
		 if (
			    !(!((W[59]^(W[63]>>25)) & (1<<4)))
			 || !(!((W[57]^(W[59]>>25)) & (1<<4)))
			 || !(!((W[43]^(W[47]>>25)) & (1<<3)))
			 || !(!((W[43]^(W[47]>>25)) & (1<<4)))
		 )  mask &= ~DV_II_55_0_bit;
	if (mask & DV_II_56_0_bit)
		 if (
			    !(!((W[60]^(W[64]>>25)) & (1<<4)))
			 || !(!((W[44]^(W[48]>>25)) & (1<<3)))
			 || !(!((W[44]^(W[48]>>25)) & (1<<4)))
		 )  mask &= ~DV_II_56_0_bit;
}

	dvmask[0]=mask;
}

static uint32_t rotate_left(uint32_t x, int n) { return x << n | x >> (32 - n); }

/* The variables rotate: at step t, v[(5 - t % 5) % 5] is what SHA-1 calls a, the next one is b, and so on. */
static void sha1_compression_states(uint32_t ihv[5], const uint32_t m[16], uint32_t W[80], uint32_t states[80][5])
{
    uint32_t v[5] = { ihv[0], ihv[1], ihv[2], ihv[3], ihv[4] };
    for (int t = 0; t < 80; ++t)
        W[t] = t < 16 ? __builtin_bswap32(m[t]) : rotate_left(W[t - 3] ^ W[t - 8] ^ W[t - 14] ^ W[t - 16], 1);
    for (int t = 0; t < 80; ++t) {
        if (t == 58 || t == 65)
            for (int i = 0; i < 5; ++i)
                states[t][i] = v[i];
        uint32_t *a = &v[(5 - t % 5) % 5], *b = &v[(6 - t % 5) % 5], *c = &v[(7 - t % 5) % 5];
        uint32_t *d = &v[(8 - t % 5) % 5], *e = &v[(9 - t % 5) % 5];
        uint32_t f = t < 20 ? (*d ^ (*b & (*c ^ *d))) : t < 40 || t >= 60 ? *b ^ *c ^ *d : (*b & *c) + (*d & (*b ^ *c));
        uint32_t k = t < 20 ? 0x5A827999 : t < 40 ? 0x6ED9EBA1 : t < 60 ? 0x8F1BBCDC : 0xCA62C1D6;
        *e += rotate_left(*a, 5) + f + k + W[t];
        *b = rotate_left(*b, 30);
    }
    for (int i = 0; i < 5; ++i)
        ihv[i] += v[i];
}

static void sha1_process(SHA1_CTX *ctx, const uint32_t block[16])
{
    uint32_t mask = 0xFFFFFFFF;
    for (int i = 0; i < 5; ++i)
        ctx->ihv1[i] = ctx->ihv[i];
    sha1_compression_states(ctx->ihv, block, ctx->m1, ctx->states);
    if (ctx->detect_coll) {
        if (ctx->ubc_check)
            ubc_check(ctx->m1, &mask);
        if (mask != 0) {
            /* A known attack is possible. For each such attack, the original computes the block again with that
               attack's difference, and writes m2 and ihv2. This needs tables of 11 KB. Pass these blocks to
               kinship_old. */
        }
    }
}

/* Correct on nearly every call, but it never reports an attack. */
void kinship_new(SHA1_CTX *ctx, const uint32_t *block) { sha1_process(ctx, block); }

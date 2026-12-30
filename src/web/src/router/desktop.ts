import { type NavigationGuardReturn, createRouter, createWebHashHistory } from 'vue-router';

import { TemplateType } from '@/core/template.ts';
import { isUserLogined, isUserUnlocked } from '@/lib/userstate.ts';

function checkLogin(): NavigationGuardReturn {
    if (!isUserLogined()) {
        return {
            path: '/login',
            replace: true
        };
    }

    if (!isUserUnlocked()) {
        return {
            path: '/unlock',
            replace: true
        };
    }

    return true;
}

function checkLocked(): NavigationGuardReturn {
    if (!isUserLogined()) {
        return {
            path: '/login',
            replace: true
        };
    }

    if (isUserUnlocked()) {
        return {
            path: '/',
            replace: true
        };
    }

    return true;
}

function checkNotLogin(): NavigationGuardReturn {
    if (isUserLogined() && !isUserUnlocked()) {
        return {
            path: '/unlock',
            replace: true
        };
    }

    if (isUserLogined()) {
        return {
            path: '/',
            replace: true
        };
    }

    return true;
}

const router = createRouter({
    history: createWebHashHistory(),
    routes: [
        { path: '/desktop-authorize', component: () => import('@/views/desktop/DesktopAuthorizePage.vue') },
        { path: '/native-session', component: () => import('@/views/desktop/NativeSessionPage.vue') },
        {
            path: '/',
            component: () => import('@/views/desktop/MainLayout.vue'),
            beforeEnter: checkLogin,
            children: [
                {
                    path: '',
                    component: () => import('@/views/desktop/HomePage.vue'),
                    beforeEnter: checkLogin
                },
                {
                    path: '/transaction/list',
                    component: () => import('@/views/desktop/transactions/ListPage.vue'),
                    beforeEnter: checkLogin,
                    props: route => ({
                        initPageType: route.query['pageType'],
                        initDateType: route.query['dateType'],
                        initMaxTime: route.query['maxTime'],
                        initMinTime: route.query['minTime'],
                        initType: route.query['type'],
                        initCategoryIds: route.query['categoryIds'],
                        initAccountIds: route.query['accountIds'],
                        initFlowDirection: route.query['flowDirection'],
                        initTagIds: route.query['tagIds'],
                        initTagFilterType: route.query['tagFilterType'],
                        initAmountFilterCents: route.query['amountFilterCents'],
                        initKeyword: route.query['keyword']
                    })
                },
                {
                    path: '/statistics/investment',
                    component: () => import('@/views/desktop/statistics/InvestmentPage.vue'),
                    beforeEnter: checkLogin
                },
                {
                    path: '/statistics/transaction',
                    component: () => import('@/views/desktop/statistics/TransactionPage.vue'),
                    beforeEnter: checkLogin,
                    props: route => ({
                        initAnalysisType: route.query['analysisType'],
                        initChartDataType: route.query['chartDataType'],
                        initChartType: route.query['chartType'],
                        initChartDateType: route.query['chartDateType'],
                        initStartTime: route.query['startTime'],
                        initEndTime: route.query['endTime'],
                        initFilterAccountIds: route.query['filterAccountIds'],
                        initFilterCategoryIds: route.query['filterCategoryIds'],
                        initTagIds: route.query['tagIds'],
                        initTagFilterType: route.query['tagFilterType'],
                        initKeyword: route.query['keyword'],
                        initSortingType: route.query['sortingType'],
                        initTrendDateAggregationType: route.query['trendDateAggregationType'],
                        initAssetTrendsDateAggregationType: route.query['assetTrendsDateAggregationType']
                    })
                },
                {
                    path: '/account/list',
                    component: () => import('@/views/desktop/accounts/ListPage.vue'),
                    beforeEnter: checkLogin
                },
                {
                    path: '/category/list',
                    component: () => import('@/views/desktop/categories/ListPage.vue'),
                    beforeEnter: checkLogin
                },
                {
                    path: '/tag/list',
                    component: () => import('@/views/desktop/tags/ListPage.vue'),
                    beforeEnter: checkLogin
                },
                {
                    path: '/template/list',
                    component: () => import('@/views/desktop/templates/ListPage.vue'),
                    beforeEnter: checkLogin,
                    props: {
                        initType: TemplateType.Normal.type
                    }
                },
                {
                    path: '/schedule/list',
                    component: () => import('@/views/desktop/templates/ListPage.vue'),
                    beforeEnter: checkLogin,
                    props: {
                        initType: TemplateType.Schedule.type
                    }
                },
                {
                    path: '/exchange_rates',
                    component: () => import('@/views/desktop/exchangerates/ListPage.vue'),
                    beforeEnter: checkLogin
                },
                {
                    path: '/budget/list',
                    component: () => import('@/views/desktop/budgets/ListPage.vue'),
                    beforeEnter: checkLogin,
                    props: route => ({
                        initType: route.query['type'],
                        initPeriodType: route.query['periodType'],
                        initViewMode: route.query['viewMode']
                    })
                },
                {
                    path: '/pairing/list',
                    component: () => import('@/views/desktop/pairingcenter/ListPage.vue'),
                    beforeEnter: checkLogin,
                    props: route => ({
                        initDomain: route.query['domain'],
                        initTab: route.query['tab']
                    })
                },
                {
                    path: '/recurring/discover',
                    redirect: {
                        path: '/action-center',
                        query: { recurring: 'history' }
                    }
                },
                {
                    path: '/action-center',
                    component: () => import('@/views/desktop/insights/InsightsPage.vue'),
                    beforeEnter: checkLogin
                },
                {
                    path: '/insights',
                    component: () => import('@/views/desktop/insights/InsightsPage.vue'),
                    beforeEnter: checkLogin
                },
                {
                    path: '/user/settings',
                    component: () => import('@/views/desktop/user/UserSettingsPage.vue'),
                    beforeEnter: checkLogin,
                    props: route => ({
                        initTab: route.query['tab']
                    })
                },
                {
                    path: '/app/settings',
                    component: () => import('@/views/desktop/app/AppSettingsPage.vue'),
                    beforeEnter: checkLogin,
                    props: route => ({
                        initTab: route.query['tab']
                    })
                },
                {
                    path: '/about',
                    component: () => import('@/views/desktop/AboutPage.vue'),
                    beforeEnter: checkLogin
                }
            ]
        },
        {
            path: '/login',
            component: () => import('@/views/desktop/LoginPage.vue'),
            beforeEnter: checkNotLogin
        },
        {
            path: '/signup',
            component: () => import('@/views/desktop/SignupPage.vue'),
            beforeEnter: checkNotLogin
        },
        {
            path: '/verify_email',
            component: () => import('@/views/desktop/VerifyEmailPage.vue'),
            props: route => ({
                email: route.query['email'],
                token: route.query['token'],
                hasValidEmailVerifyToken: route.query['emailSent'] === 'true'
            })
        },
        {
            path: '/forgetpassword',
            component: () => import('@/views/desktop/ForgetPasswordPage.vue'),
            beforeEnter: checkNotLogin
        },
        {
            path: '/resetpassword',
            component: () => import('@/views/desktop/ResetPasswordPage.vue'),
            props: route => ({
                token: route.query['token']
            })
        },
        {
            path: '/oauth2_callback',
            component: () => import('@/views/desktop/OAuth2CallbackPage.vue'),
            props: route => ({
                token: route.query['token'],
                provider: route.query['provider'],
                platform: route.query['platform'],
                userName: route.query['userName'],
                errorCode: route.query['errorCode'],
                message: route.query['message']
            })
        },
        {
            path: '/unlock',
            component: () => import('@/views/desktop/UnlockPage.vue'),
            beforeEnter: checkLocked
        },
        {
            path: '/:pathMatch(.*)*',
            redirect: '/'
        }
    ],
})

export default router;
